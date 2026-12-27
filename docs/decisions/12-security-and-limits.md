# Security posture, budgets, timeouts, and host limits

> Scope: security posture and limits — auth, budgets, timeouts, rate/CORS, host bounds, and fail-closed rules.
>
> Part of the atomic-router ADR log — index: [`../decisions.md`](../decisions.md). ADR IDs are permanent addresses; the cluster is a filing location only.

---

### D59. Deadlines, cancellation, CPU/memory budgets and concurrency limits

*2026-12-23*

**Decision.** Timeouts are boot settings `[timeouts]` (ms unless suffixed `_s`), with
defaults: `first_event_ms = 30000` (per provider attempt, invoke start → first response
event; before commit, exceeding fails the attempt and failover may proceed; for
non-streaming standardized calls it bounds the whole attempt); `idle_ms = 60000` (max gap
between response events after commit → in-protocol stream error); `total_ms = 600000`
(whole logical client request, all rounds and attempts); per-surface invocation deadlines
`tool_run_ms = 60000`, `media_ms = 300000`, `decision_ms = 30000`, `audio_ms = 300000`,
`embedding_ms = 30000`; realtime `realtime_idle_s = 300`, `realtime_max_s = 3600`.
**Cancellation**: client disconnect, or failover abandoning an attempt, cancels the
invocation in `provider_host` (drops the guest future, resets/recycles the instance, drops
the module's upstream request). A realtime session ends on client close, peer close, idle
or max duration; the host drops the session handle (the module closes its upstream socket)
and closes the WebSocket. **Budgets**: per invocation `cpu_budget_ms = 5000` on Wasmtime
epochs (structured abort `cpu_budget`) and `memory_mib = 256` per instance; a realtime
session gets a fresh CPU budget per event dispatch on one instance. **Limits**:
`max_instances = 64` (pooled pre-instantiated instances, one per active invocation; extra
calls wait), `max_realtime_sessions = 16`, `body_limit_bytes = 10485760` (413 beyond),
`max_plugin_bytes = 67108864`; `tool_rounds` (D61), `telemetry_queue` (D68),
`refresh_min_interval_ms` (D77). **Concurrency**: invocations borrow an instance from the
pool and return it reset; `store` serializes writes; `catalog` is served from an immutable
snapshot swapped on change; telemetry is asynchronous.

**Why.** One scalar timeout applied to every surface had no value, no locus and no cancel
path; media jobs and realtime sessions span different timescales.

**Cost.** More boot knobs; modules must tolerate cancellation mid-stream.

---

### D69. Threat model and security posture: admin bearer token, redaction, unsigned-but-hashed plugins

*2026-12-23*

**Decision.** Trust boundary: loopback on a single-developer machine. All three listeners
bind `127.0.0.1`. The data plane and the MCP plane accept any key or none (D15); the admin
API requires `Authorization: Bearer <token>`, where the token is 32 random bytes
(lowercase hex) in `<managed_dir>/admin.token`, mode 0600, generated at first boot (401
`unauthorized` otherwise). No CORS headers; JSON bodies on POST/PUT (multipart for STT) —
which blocks casual cross-origin browser calls. Threat model in `spec/security.md`:
malicious website / DNS rebinding → loopback bind, no CORS, admin token, JSON content-type;
malicious plugin → default-deny WASI, one preopen `/data`, exact-host HTTP allowlist from
`hosts`, CPU and memory budgets, settings scoped to the calling plugin; trust anchor is the
pinned release tag, the wasm sha256 is recorded at install and shown by `admin_plugins_get`,
**no signature in v1**; other local processes → may spend on data/MCP (accepted, D15), may
not read settings without the 0600 token file. Secret settings are masked in
`admin_settings_list` (`"••••"`) unless `reveal=true`; keys never appear in records, errors
or logs. Request identity is the request id (`X-Request-Id`, D54).

**Why.** No threat model existed, admin auth was absent from the ledger, and "authenticate"
in a flow contradicted any-key.

**Cost.** One token file to manage; data and MCP stay any-key by design.

---

### D79. Admin auth: the bearer token gates the REST admin listener only; MCP admin tools are any-key

*2026-12-23*

**Decision.** The `Authorization: Bearer <token>` check (`<managed_dir>/admin.token`, D69) is
required on every `/api/v1/admin/*` request and on nothing else. The 19 `admin_*` MCP tools
ride the any-key MCP plane (D15): an agent that can reach `/mcp` reads settings (secrets
masked unless `reveal=true`) and changes configuration without the token. Supersedes the
D69 sentence "other local processes … may not read settings without the 0600 token file"
and states the one rule in architecture §3/§6.3/§10/§11/§12 and `spec/security.md`.

**Why.** D69 promised the token protects configuration while the admin tools on the MCP
plane could call `admin_settings_set` and `admin_settings_list?reveal=true`; the spec
contradicted itself in two files.

**Cost.** The token protects scripts' REST door, not configuration against a local process
that can reach the MCP port — accepted (loopback, single developer).

---

### D82. Timeouts scoped per surface, `describe_ms`/`install_ms`, pool and overload; boot config canonical

*2026-12-23*

**Decision.** Boot config is exactly the tables in `spec/data-shapes.md` §2:
`[listen] [database] [paths] [plugins] [timeouts] [limits] [telemetry]` (no `[refresh]`;
`refresh_min_interval_ms` lives in `[limits]`; D71's `[refresh]` mention is superseded).
Unknown keys, bad TOML or bad values fail boot with a message naming the key. Each timeout
has one scope:

| key | default | scope |
| --- | --- | --- |
| `first_event_ms` | 30000 | chat: one attempt, invoke start → first response event (non-streaming: whole attempt); realtime: session open, invoke start → first server event |
| `idle_ms` | 60000 | chat after commit: max gap between response events → in-protocol error |
| `total_ms` | 600000 | every non-realtime logical request: all rounds, attempts and pool-queue wait; expiry → `timeout` 504 before commit, in-protocol error after |
| `decision_ms` / `embedding_ms` / `audio_ms` | 30000 / 30000 / 300000 | the whole attempt of that complete-only surface |
| `tool_run_ms` / `media_ms` | 60000 / 300000 | the whole opaque attempt for `surface = tool` / `media` |
| `realtime_idle_s` / `realtime_max_s` | 300 / 3600 | realtime after open: max gap between events / total session |
| `describe_ms` / `install_ms` | 5000 / 30000 | one `describe()` call / one `install()` hook call |

Queue wait counts only against `total_ms`, never against an attempt deadline; an attempt
deadline starts when the invocation acquires an instance. Realtime sessions are bounded by
`realtime_max_s`/`realtime_idle_s` only (`first_event_ms` bounds the open); `total_ms` and
`idle_ms` do not apply to them. `describe()`, `install()` and `invoke()` all run with
`cpu_budget_ms = 5000` and `memory_mib = 256` per instance; a describe/install trap or
deadline maps to `install_failed` (install) or `status = 'error'` (refresh/boot).

**Pool and overload.** `max_instances = 64` is the global cap on concurrently executing
wasm instances across all plugins (created lazily per plugin, returned reset); further
invocations wait in one global FIFO queue (no bound; `total_ms` bounds the wait). Realtime
sessions pin one instance for their lifetime and count against `max_instances`; at most
`max_realtime_sessions = 16` concurrent sessions; the next one is rejected before upgrade
with HTTP 503 `overloaded` (OpenAI envelope, `details {limit: "max_realtime_sessions"}`).
Invocations are never rejected as `overloaded` — they queue. Aggregate memory ceiling is
64 × 256 MiB = 16 GiB worst case.

**Why.** Two timeout vocabularies had no precedence, `describe`/`install` could hang boot, and
capacity numbers had no overflow behaviour.

**Cost.** More boot keys; queue wait can consume a request's `total_ms`.

---

### D135. MCP secret reveal gate, 0600 state files, MCP Host allowlist (issues #9, #10)

Security fixes for the any-key MCP plane and the local state directory (2026-12-24):

- **MCP `reveal=true` is gated.** `admin_settings_list {"reveal": true}` over the MCP plane
  returns plaintext secret values only when `[mcp] reveal_secrets = true` (default
  `false`) or the MCP request carries the admin bearer token (`Authorization: Bearer
  <token>` from `admin.token`, constant-time match). Otherwise the call is treated as
  `reveal=false` and secrets stay masked `"••••"` (unset stays `null`) — the `Setting`
  shape does not change. REST `GET /api/v1/admin/settings?reveal=true` is still gated by
  the admin bearer middleware and keeps returning plaintext. A wrong bearer does not unlock
  reveal. The check lives in `mcp` (`server.rs::mcp_reveal_allowed`), not in `control`:
  the admin op stays parity-identical, and only the MCP transport knows whether the
  request authenticated. Masking instead of 401/403 keeps agents working (they still get
  the full settings list) and the masked value is the existing one.
- **State files are operator-only (0600).** `store::Db::open` creates `router.sqlite3`
  `0600` before SQLite opens it and tightens the file plus existing `-wal`/`-shm` sidecars
  to `0600` on every open (a failed chmod on an existing file fails the open/boot rather
  than silently keeping it readable); boot calls `Db::tighten_state_permissions()` again
  after the first writes. Permissions are POSIX mode bits only (no encryption at rest).
  `admin.token` stays `0600`, and an existing token must now be at least 32 ASCII graphic
  characters (no whitespace) or boot fails naming the file. First-boot `config.toml` is
  written `0600` too (it can hold `[auth] data_tokens`, D136).
- **MCP Host allowlist derived from the listener.** rmcp's built-in `allowed_hosts`
  (loopback only) is replaced by a router middleware (`mcp::hosts::HostAllowlist`) applied
  to `/mcp`: loopback (`localhost`, `127.0.0.1`, `::1`) is always allowed; a specific
  `listen.mcp` bind IP is allowed; a wildcard bind (`0.0.0.0` / `::`) additionally accepts
  any IP-literal `Host` (so the host's LAN IP works without interface enumeration); a
  non-IP `listen.mcp` hostname and every `[mcp] allowed_hosts` entry (host or `host:port`,
  IPv6 bracketed) are allowed; anything else is 403 `Forbidden: Host header is not
  allowed`, missing Host is 400. The allowlist is logged at boot (`mcp Host allowlist`);
  the wildcard rule is shown as `<any-ip-literal>`.

**Why.** Anyone who could reach `/mcp` could read every provider key with one
unauthenticated call and the database holding the same keys was world-readable on a
shared host; binding MCP to a LAN address failed with a 403 that nothing documented.
`[mcp] reveal_secrets` is the explicit operator opt-in for LAN agents; the admin bearer is
the existing secret an operator already has. The Host policy keeps rmcp's DNS-rebinding
intent while making deliberate LAN binds work.

**Cost.** On a wildcard MCP bind any IP-literal `Host` is accepted (a DNS-rebinding page
can use an IP literal; the data plane has no Host check and MCP admin tools are any-key
anyway) — hostnames still need `[mcp] allowed_hosts`. Agents that relied on
unauthenticated `reveal=true` now get `"••••"` until the bearer is sent or the operator
sets `[mcp] reveal_secrets = true`. `-wal`/`-shm` tightening inherits the process umask
between creation and the chmod inside `Db::open` (the DB is opened before the listeners
bind).

**Refs.** `crates/mcp/src/{hosts.rs,lib.rs,server.rs}`; `crates/control/src/{auth.rs,settings.rs}`;
`crates/store/src/db.rs`; `crates/config/src/schema.rs`; `config/default.toml`;
`crates/atomic-router/src/lib.rs`; `spec/security.md`; `spec/data-shapes.md` §2, §6, §7;
`SECURITY.md`; `skills/atomic-router/SKILL.md`; tests `p8_security_ops.rs`,
`p8_mcp_reveal_*`, `p8_mcp_host_*`, `p8_state_db_*`.

---

### D136. Self-hosting ops hardening (issue #16)

The bounded, high-value subset of the self-hosting checklist; the rest is listed under
**Deferred**. Every addition is default-off or default-unchanged except the health routes,
audit log lines and the warning on non-loopback binds.

- **Status endpoints.** `GET /healthz` → `200 {"status":"ok"}` and `GET /readyz` → `200
  {"status":"ready"}` / `503 {"status":"not_ready"}` (database answers `PRAGMA
  user_version`) on all three listeners, without auth, as explicit routes before the admin
  SPA fallback. `GET /metrics` on the admin listener (no auth) returns Prometheus text
  `0.0.4` with aggregate counters only: `atomic_router_uptime_seconds`,
  `atomic_router_requests_total{kind}`, `atomic_router_request_errors_total`,
  `atomic_router_cost_usd_total`, `atomic_router_plugins`, `atomic_router_entries`
  (new `store::Db::request_metrics`). No secrets. Auth stays off these paths: they are
  liveness/scrape surfaces; the admin listener's `/api/v1/admin/*` bearer check is
  unchanged.
- **Admin token lifecycle.** Comparison is constant-time (`shared::auth::constant_time_eq`);
  a token must be at least 32 ASCII graphic characters (`MIN_ADMIN_TOKEN_LEN`, boot
  validation); the auth middleware re-reads `<managed_dir>/admin.token` on each request
  (falling back to the boot token with a WARN if the file is unreadable/invalid) so
  `atomic-router rotate-admin-token` — a new clap subcommand with the global `--config` —
  rewrites the file atomically (`admin.token.tmp` → rename, mode `0600`, 32 random bytes
  hex, preserving an existing file's owner/group) and the old token stops working
  immediately, without a restart. First-boot `config.toml` is written `0600` (it can hold
  `[auth] data_tokens`).
- **Audit log.** `#[admin_op]` emits one INFO `admin op` line per call with `op` (the MCP
  tool name), `surface` (`rest` | `mcp`), `ok`, and on failure `error_code`
  (including argument-extraction failures); admin REST bearer rejections log an INFO
  `admin auth rejected` line. Request bodies, arguments and secrets are not logged. Admin
  ops still do not create `requests` rows (D68).
- **Local plugin install is a client error when the file is bad.** For a `/abs/file.wasm`
  source, an unreadable/missing file, a file over `max_plugin_bytes`, or a describe
  failure (not a component, trap, timeout) is `400 invalid_request` with
  `details.field = "source"` instead of `502 install_failed`. GitHub fetch/describe
  failures and hook failures stay `502 install_failed` with `details.stage`. A failed
  fresh install removes the whole `plugins/<slug>/` directory it created (not only
  `data/`), the module file and any catalog rows; an update failure still restores the
  previous record, module and catalog and keeps the data directory. Incompatible installs
  keep their record, `module.wasm` and (on an update) the existing data directory as
  before.
- **Alias charset.** `admin_aliases_set` accepts 1..=100 characters of
  `[A-Za-z0-9._:-]` (no `/`, whitespace or control characters); anything else is `400
  invalid_request`, `details.field = "alias"`. An accepted alias always round-trips
  through `/api/v1/admin/aliases/{alias}` and routes as a model name.
- **Opt-in data-plane hardening (config-gated, defaults unchanged).** `[auth]
  data_tokens = []`: when non-empty, data-plane requests (except `/healthz`, `/readyz`)
  must carry `Authorization: Bearer <token>` or `x-api-key: <token>` matching one entry
  (constant-time, entries ≥ 8 ASCII graphic chars); missing/wrong → `401 unauthorized` in
  the OpenAI envelope with `X-Request-Id`. `[limits] rate_limit_rpm = 0`: when > 0, a
  fixed 60-second window per presented token (`"anonymous"` for every request when
  `[auth] data_tokens` is empty, so a client-supplied key cannot mint buckets) allows that
  many requests; excess → `429` with code `overloaded`, `details.limit =
  "rate_limit_rpm"`, `X-Request-Id` (the closed error set is unchanged; the `overloaded`
  kind carries status 429 for this case). `[cors] allowed_origins = []`: when non-empty,
  `"*"` or exact `scheme://host[:port]` origins get `Access-Control-Allow-Origin` +
  `Vary: Origin` on responses, and `OPTIONS` is answered `204` with allow-methods/headers
  before auth (preflights carry no token); with the default empty list there are no CORS
  headers and `OPTIONS` stays 405 on a known path. `/healthz` and `/readyz` bypass auth,
  rate limiting and CORS.
- **Exposure warning.** Every listener bound to a non-loopback address (including
  wildcard) logs a WARN naming the listener and that plane's exposure (data any-key
  unless `data_tokens`; MCP any-key with admin tools; admin REST bearer-gated but
  health/metrics/UI unauthenticated).
- **Packaging.** `docs/self-hosting.md` carries example systemd unit and Dockerfile (with
  `/data` owned by the service user and an explicit `0.0.0.0` container config) plus
  backup (`sqlite3 .backup`, `0700` directory, `0600` files), token rotation (run as the
  service user), metrics/scrape and reverse-proxy notes.

**Deferred.** TLS termination and certificate handling (use a reverse proxy); a stored
`api_keys` table (tokens live in the boot config only); multi-process or persistent rate
limits (the limiter is in-memory per process, fixed window, no `Retry-After`); CORS
credentials/cookies; per-origin method lists; admin UI controls for tokens/tokens
config; first-class launchd plist.

**Why.** A self-hosted deployment needs liveness/scrape endpoints that are not the SPA
fallback, a rotatable admin secret, a log of who called what, 4xx for client-caused
install errors, and a way to put a shared box behind token auth without changing the
zero-setup loopback default (D15). Keeping every new knob off by default preserves the
existing contract and tests.

**Cost.** The admin listener's `/metrics` is unauthenticated (aggregate counts only; bind
it to loopback or a trusted network); the auth middleware stats `admin.token` per admin
request (one tiny file read; fine for a local tool); a live-reloaded token means deleting
the file falls back to the boot token until restart.

**Refs.** `crates/atomic-router/src/{lib.rs,main.rs}`; `crates/control/src/{auth.rs,ops.rs,aliases.rs,plugins.rs}`;
`crates/control-macros/src/lib.rs`; `crates/store/src/records.rs`; `crates/ingress/src/{lib.rs,routes.rs,security.rs}`;
`crates/mcp/src/lib.rs`; `crates/admin-ui/src/lib.rs`; `crates/shared/src/auth.rs`;
`crates/config/src/schema.rs`; `config/default.toml`; `docs/self-hosting.md`;
`spec/security.md`; `spec/data-shapes.md`; tests `p8_security_ops.rs`.

---

### D199. File permission hardening: `umask(0o077)` and 0700 dirs / 0600 files

*2026-12-25*

**Decision.** The router sets `umask(0o077)` at startup (`main.rs`) and boot tightens the
managed tree: `managed_dir`, `plugins/`, `models/`, `logs/`, each `plugins/<slug>/` and
its `data/` are mode `0700`; `config.toml`, `admin.token`, `run.json`, `router.sqlite3` +
`-wal`/`-shm`, `module.wasm`, plugin `/data` files and log files are `0600`. Install paths
create plugin/data dirs `0700` and write `module.wasm` `0600` (and tighten the data tree
after an install hook); config bootstrap creates the state dirs `0700` and keeps
`config.toml` `0600`; service install creates the log dir `0700` and log files `0600`
(plus `Umask 0077`/`Umask` 63 in the unit). Guest-written `/data` files inherit `0600`
from the process umask (verified for the jobs profile/resume/applications files).

**Why.** Tryouts found `~/.atomic-router` 0755, plugin dirs 0755, `module.wasm` 0644,
`profile.json`/`resume.md`/`applications.jsonl` 0644 (PII) and service logs 0644, while
docs only promised 0600 for sqlite/admin.token/config.

**Cost.** State files/dirs are no longer group/world-readable (shared-user setups must
chown/copy as the service user); a boot pass chmods existing state files (symlinks
skipped) and logs a WARN on failure.

**Refs.** D135, D136, D197; `crates/atomic-router/src/{main.rs,lib.rs,service.rs}`,
`crates/config/src/bootstrap.rs`, `crates/control/src/{lib.rs,plugins.rs}`;
`spec/security.md`, `spec/data-shapes.md` §2.

**Tests.** `p17_permissions_tightened_to_0700_and_0600`,
`p14_macos_service_install_status_uninstall_with_launchctl_shim` (log dir/file modes),
`p14_linux_service_install_status_uninstall_with_systemctl_shim`.

---

### D211. `[mcp] require_token`: opt-in token auth on the MCP plane; `admin_connect_info.mcp_requires_token`

*2026-12-25*

**Decision.** New `[mcp] require_token = false` boot-config key (embedded default
`config/default.toml`, schema/validation, `spec/data-shapes.md` §2). When `true`:
(1) `[auth] data_tokens` must be non-empty — validation fails with config key
`mcp.require_token` (`requires at least one [auth] data_tokens entry`) when it is empty;
(2) every `/mcp` request (`initialize` included, POST and GET; `/mcp/` treated the same)
must carry `Authorization: Bearer <token>` or `x-api-key: <token>` matching one of
`[auth] data_tokens` (constant-time compare), else HTTP 401 with the data-plane
`unauthorized` OpenAI envelope (`{"error":{"message","type":"unauthorized","param":null,
"code":"unauthorized"}}`). The MCP middleware order is Host allowlist (403) → token (401)
→ method (`GET` 405 with `Allow: POST`) → body; `GET /healthz` and `GET /readyz` on the
MCP listener stay unauthenticated. With `require_token = false` the MCP plane stays
any-key (D15, D79). `admin_connect_info` (`GET /connect`) gains
`mcp_requires_token: bool` (REST/MCP parity, no new secret); `atomic-router connect`
prints an MCP-auth line when true; the Connect page shows a one-line note when true
(`ui/dist` rebuilt). `docs/self-hosting.md` LAN sample binds MCP and shows
`require_token = true` with the warning that by default `/mcp` exposes all 20 admin tools.

**Why.** `[auth] data_tokens` only gated the data plane, so a LAN MCP bind
(`0.0.0.0:8788`) exposed all 20 `admin_*` tools (settings writes, plugin install/remove,
prices, aliases, records) to anyone who could reach the port; operators need one config
switch that closes the agent-facing admin plane with the same tokens.

**Cost.** An MCP client on a `require_token = true` instance must send the data token on
every request (including `initialize`) and the admin bearer-reveal shortcut still needs
the admin token; switching requires at least one `[auth] data_tokens` entry and a restart.

**Refs.** D15, D79, D135, D136, D203, D209; `config/default.toml`,
`crates/config/src/schema.rs`, `crates/mcp/src/lib.rs`, `crates/control/src/{lib.rs,connect.rs}`,
`crates/atomic-router/src/lib.rs`, `ui/src/{lib/types.ts,pages/Connect.tsx}`;
`spec/data-shapes.md` §2/§4/§6/§7, `spec/security.md`, `skills/atomic-router-security/SKILL.md`.

**Tests.** `p8_mcp_require_token` (401 without/wrong token on `initialize`, `tools/call`
and GET; Bearer and `x-api-key` accepted; `/healthz` open; empty `data_tokens` boot
config error), `p16_connect_mcp_requires_token_flag` (flag true over REST/MCP parity,
401/200 over MCP), `config::schema::tests::mcp_auth_cors_and_rate_limit_parse_and_validate`
(`require_token` parse + validation), `p7_admin_ui` bundle string.

---

### D217. Nested `call-plugin` shares the outer pool permit; deadline-aware nesting

*2026-12-25*

**Decision.** `ProviderHost::invoke` acquires a pool permit only when
`invocation.context.depth == 0`, waiting with `timeout_at(outer_deadline)` when the
context carries one (queue wait stays bounded by `total_ms`); a nested `call-plugin`
invocation (depth > 0) runs under the caller's permit. Nested deadlines stay
`min(dependency surface deadline, remaining outer deadline)`. H-1.

**Why.** Nested calls double-held the global semaphore; with `max_instances` small,
callers waited for a second permit while holding the first and all failed at the attempt
deadline (30–60 s). One permit per request tree removes the cycle.

**Cost.** Concurrent wasm instances can exceed `max_instances` by the nested trees
(depth ≤ 8); guest CPU/memory limits still apply per store.

**Refs.** `crates/provider-host/src/invoke.rs` (`invoke`, `InvokeStream._permit`),
`spec/data-shapes.md` §2, `spec/provider-contract.md`.

**Tests.** `p12_nested_calls_do_not_starve_a_small_pool` (32 concurrent depth-2 calls,
`max_instances = 4`).

---

### D222. Admin token re-read fails closed

*2026-12-25*

**Decision.** `Control::current_admin_token()` returns `Option<String>`; a missing,
unreadable, empty or malformed `<managed_dir>/admin.token` yields `None`, logs a WARN
naming the file and `atomic-router rotate-admin-token`, and `admin_token_matches` returns
false (REST admin and the MCP reveal shortcut are 401). S-03.

**Why.** Deleting/truncating the token file left the stale boot token valid until restart.

**Cost.** If the token file is temporarily unreadable admin requests fail until the file
is valid again; no stale-token fallback.

**Refs.** `crates/control/src/lib.rs`; `spec/security.md`.

**Tests.** `p8_admin_token_file_fails_closed`.

---

### D223. Host-side memory bounds: table limits, stream caps, bounded channels

*2026-12-25*

**Decision.** Store limits pair `memory_size` with `table_elements = memory_mib × 1024`,
instances 16, tables 16, memories 8 and `trap_on_grow_failure(true)`. Stream pipes use a
bounded 64-chunk channel with backpressure (`ChannelConsumer` returns `Pending` when
full); a nested `call-plugin` stream is collected up to 64 MiB and then fails
`provider_error {502, stream_overflow}`; `http-fetch` keeps its 64 MiB response cap while
reading chunk-by-chunk; guest `log` messages are capped at 8 KiB with control characters
replaced. Specs now state these exact caps instead of an absolute 256 MiB claim. S-04/M-6.

**Why.** `StoreLimits` covered linear memory only; host buffers were unbounded and the
docs overstated the memory bound.

**Cost.** A slow stream consumer applies backpressure to the guest; nested streaming
dependencies beyond 64 MiB fail.

**Refs.** `crates/provider-host/src/invoke.rs`, `crates/provider-host/src/realtime.rs`,
`crates/provider-host/src/host_api.rs`; `spec/security.md`, `spec/data-shapes.md` §2.

**Tests.** `provider-host::host_api::tests::log_messages_are_bounded_and_single_line`;
existing stream/realtime suites.

---

### D224. Cumulative `cpu_budget_ms` per invocation

*2026-12-25*

**Decision.** A store's CPU epoch callback decrements one shared remaining-tick counter
created at store creation; `InvokeStream::next_item` only re-bases the epoch deadline
(idle wall time does not consume CPU budget) and never refills the remaining ticks.
Realtime sessions likewise no longer refill per event. M-7.

**Why.** Re-arming per streamed item / realtime event meant a plugin could burn
`cpu_budget_ms` per event (total guest CPU effectively unbounded up to `total_ms`).

**Cost.** Long streaming/realtime invocations are bounded by one `cpu_budget_ms` total;
a healthy long stream that used to exceed 5 s total CPU without trapping now traps.

**Refs.** `crates/provider-host/src/invoke.rs` (`HostState.cpu_remaining`,
`arm_cpu_budget`), `crates/provider-host/src/realtime.rs`; `spec/security.md`,
`spec/data-shapes.md` §2.

**Tests.** Architecture/unit coverage via existing timeout/conformance CPU tests (a hot
stream fixture would require changing `crates/test-plugin/src/lib.rs`).

---

### D225. Scheme-aware descriptor `hosts` allowlist

*2026-12-25*

**Decision.** Descriptor `hosts` entries accept an optional `http://`/`https://`/`ws://`/
`wss://` scheme before `hostname[:port]` (validated in `shared::validate`). A
scheme-qualified entry matches only that request scheme; a bare entry keeps the existing
any-scheme/any-port (or exact-port) behaviour. `url_allowed` applies the same rule to
initial requests, redirects and `ws-connect`. S-05.

**Why.** A host intended for HTTPS could be used with `http://`/`ws://`, downgrading
bearer keys/plaintext traffic.

**Cost.** Additive; existing bare-host descriptors behave as before.

**Refs.** `crates/shared/src/validate.rs`, `crates/provider-host/src/host_api.rs`;
`spec/provider-contract.md` host grammar, `spec/security.md`, `spec/data-shapes.md` §9.

**Tests.** `host_api::tests::allowlist_matching` (scheme matrix), `shared::validate`
`host_rules` (scheme-qualified accepted, bad schemes rejected).

---

### D226. `[limits] rate_limit_rpm` and `[cors] allowed_origins` on `/mcp`

*2026-12-25*

**Decision.** The `/mcp` middleware applies the same fixed-window `rate_limit_rpm` limit
keyed by the presented `Authorization: Bearer`/`x-api-key` token (`"anonymous"` when
absent; 429 OpenAI envelope + `Retry-After`), handles `OPTIONS` preflight before auth when
`allowed_origins` is non-empty, and adds CORS headers to `/mcp` responses/errors. S-06.

**Why.** LAN `require_token` deployments had no throttling of token attempts and browser
MCP clients failed CORS preflight; the docs implied both applied to exposed routers.

**Cost.** One in-memory fixed-window counter on the MCP state.

**Refs.** `crates/mcp/src/lib.rs` (`McpConfig`, `McpRateLimiter`, middleware),
`crates/atomic-router/src/lib.rs`; `spec/data-shapes.md` §2/§7, `spec/security.md`.

**Tests.** `p8_mcp_rate_limit_and_cors`.

---

### D227. Sanitize upstream error text before it becomes `error_message`

*2026-12-25*

**Decision.** `RouterError::provider_error` sanitizes the provider message through
`shared::text::sanitize_error_text`: control characters/newlines become spaces, whitespace
collapses, and the result is capped at 200 chars (`…` when truncated). Records/CSV keep
that bounded upstream error text; the docs state it may contain provider-echoed content.
S-07 (record storage itself — `telemetry/src/writer.rs` — is owned by K-ux; sanitization
happens where provider errors are constructed).

**Why.** Raw upstream bodies (500 chars, newlines/control chars, echoed prompt text) were
persisted verbatim while docs promised "never content or secrets".

**Cost.** Provider error messages longer than 200 chars are truncated; message wording
shown to clients is sanitized.

**Refs.** `crates/shared/src/text.rs`, `crates/shared/src/error.rs`;
`spec/security.md`, `spec/data-shapes.md` §1/§8.

**Tests.** `shared::error::tests::provider_error_sanitizes_message_and_caps_length`,
`shared::text::sanitize_tests::sanitize_error_text_strips_controls_and_caps`.

---

### D228. Bounded streaming GitHub fetch and shared HTTP client

*2026-12-25*

**Decision.** `github_fetch(url, budget, max_bytes)` reads the response with `chunk()`,
fails early when `Content-Length` exceeds the cap or while streaming past it, and uses a
process-wide `reqwest::Client` (redirects still manual, token still base-origin only).
`fetch_plugin`/`fetch_default_asset` pass `max_plugin_bytes`; `github_latest_tag` uses an
8 MiB metadata cap. The `http_fetch` host call also reuses a shared client and follows
redirects manually, re-checking the host allowlist per hop; `ws-connect`/`ws-handle.send`
carry 30 s host timeouts. S-09/M-4/L-8.

**Why.** `Response::bytes()` buffered an unbounded body before the size check; a new
client per fetch/host call lost connection reuse; WS calls had no own timeout.

**Cost.** Redirect handling is manual in both paths (same semantics: ≤10 hops, method
downgrade on 301/302/303).

**Refs.** `crates/control/src/plugins.rs`, `crates/atomic-router/src/lib.rs`,
`crates/provider-host/src/host_api.rs`.

**Tests.** `control::tests::github_fetch_caps_the_body_early` (Content-Length and
streaming caps).

---

### D248. Streaming keepalive and the timeout model: per-format keepalive frames, content vs wire commit, new defaults, per-entry `timeout_ms`, opt-in per-request headers

*2026-12-26*

**Decision.** **Keepalive.** A streaming chat request (all three wire formats) returns its
200 response and SSE headers as soon as the request is validated and the attempt loop
starts — before the first upstream frame — with `Content-Type: text/event-stream`,
`Cache-Control: no-cache`, `X-Accel-Buffering: no`. While a stream is open between real
frames (before the first content frame, between deltas, between tool rounds) the router
writes a keepalive every `[timeouts] keepalive_ms` (default 15000, `0` = off, otherwise
`1000..=300000`), reset after every real frame, **never** after the terminal frame:
Chat Completions `: keepalive\n\n`; Responses `event: keepalive\ndata: {"type":"keepalive"}\n\n`;
Anthropic Messages `event: ping\ndata: {"type":"ping"}\n\n`. Keepalives are wire bytes,
not content: they do not set the content commit point (failover stays possible before the
first real frame), do not reset `first_event_ms` / `idle_ms`, carry no tokens and no
attempt row. Two booleans: `headers_sent` (wire commit) and `content_committed` (failover
boundary). A pre-content failure after headers went out is an in-protocol SSE error frame
on HTTP 200 (no `[DONE]` after an error); before headers it stays HTTP 504 as today.
**Timeouts.** `[timeouts]` (ms unless `_s`, `0` = disabled, negative rejected, above 30
days `2_592_000_000` ms / `2_592_000` s rejected): `keepalive_ms = 15000`,
`first_event_ms = 2700000`, `idle_ms = 2700000`, **new** `nonstream_ms = 1200000`,
`total_ms = 0` (was 600000), `tool_run_ms = 60000`, `media_ms = 300000`,
`decision_ms = 30000`, `audio_ms = 300000`, `embedding_ms = 30000`,
`realtime_idle_s = 300`, `realtime_max_s = 3600`, `describe_ms = 5000`,
`install_ms = 30000`, `sync_ms = 180000`, **new** `connect_ms = 10000` (replaces the
hard-coded 10 s host `http-fetch` connect timeout), **new** `allow_request_override =
false`. Semantics: `first_event_ms` (streaming attempt) and `nonstream_ms` (whole attempt
for `stream=false`, all three formats) run from invoke start to the first **content/state**
frame — upstream pings, comments and empty deltas do not satisfy them; `idle_ms` runs
after content commit and is reset only by content/state frames; `total_ms > 0` caps the
whole logical request (all rounds, attempts, pool wait, tool time); `connect_ms` bounds
the host HTTP connect; `decision_ms` / `embedding_ms` / `audio_ms` / `tool_run_ms` /
`media_ms` / `realtime_*` unchanged in scope. Per-entry override: an optional
`timeout_ms: u64` on descriptor `model` and entry `manifest` (the WIT records `model` and
`manifest` gain `timeout-ms: option<u64>`); absent → the surface's global key; `> 0` →
attempt deadline for that entry (capped by `total_ms` when set and by 30 days; a wasm
module cannot raise a deadline above the config clamp); `0` → no deadline for that entry
(e.g. a 7-day batch `timeout_ms = 604_800_000`, a 24 h render `86_400_000`). Per-request
override only when `allow_request_override = true`: `x-atomic-router-timeout-ms` (caps
`total_ms`), `x-atomic-router-first-event-ms`, `x-atomic-router-idle-ms`,
`x-atomic-router-keepalive-ms`, each clamped to 30 days and to its config maximum;
ignored when off. `details.deadline` vocabulary: `first_event_ms`, `nonstream_ms`,
`idle_ms`, `total_ms`, `tool_run_ms`, `media_ms`, `decision_ms`, `audio_ms`,
`embedding_ms`, `realtime_idle_s`, `realtime_max_s`; Anthropic 504 maps to
`timeout_error`. **Contract rule (0.2.0 stays).** The descriptor fields are additive
optionals, so the contract string and the `describe().contract` predicate stay
`atomic-router:provider@0.2.0`; the host's WIT is the authoritative layout. Component-model
records are positional, so a module built against the pre-D248 WIT does not type-check
against a 0.4.0 host and is recorded `incompatible`; the v0.4.0 release rebuilds all eight
shipped providers from the new WIT and the updater reinstalls default plugins from the new
tag (D247). Third-party providers rebuild against the 0.4.0 `wit/provider.wit`. A bump to
0.3.0 is deferred to the next interface change that is not additive.

**Why.** The router sent no bytes before the first upstream event (`ChatSession::start()`
drove until the first frame, then built the response), and `first_event_ms = 30 s`,
`idle_ms = 60 s`, `total_ms = 600 s` contradicted the requirement (15-min non-streaming
work, chunks up to 45 min into a stream, tool calls lasting days). Every hop under a
45-minute silence has an idle timeout far below it: nginx `proxy_read_timeout` 60 s, AWS
ALB 60 s, Cloudflare 125 s (524), Node undici `headersTimeout`/`bodyTimeout` 300 s,
Anthropic SDK streaming idle 300 s, Codex stream idle 300 s, Claude Code watchdog 300 s;
Switchyard 0.5.0's server never emits keepalives and drops upstream comment frames, so
only the router can keep the connection alive. Keepalives must be valid for each parser:
OpenAI comments are ignored by every compliant parser but do not satisfy application-level
timers (Codex), Anthropic documents `event: ping`, Responses has OpenAI's own
`{"type":"keepalive"}` event (every 30 s since 2026-02); 15 s is a 4× margin under the
60 s proxy defaults and matches axum's `KeepAlive` default and LiteLLM's example (LiteLLM
clamps 1–300 s). `total_ms` as a 10-minute request cap has to be opt-in because a tool
call may legitimately run for days; a per-entry `timeout_ms` belongs with the thing that
knows how long the call takes. Research: `r2-streaming-timeouts` (R1–R4).

**Cost.** Keepalives keep a failing connection open until `first_event_ms` / `idle_ms`
(45 min) unless `total_ms` is set; `total_ms = 0` removes the default whole-request cap
(watchdog is `idle_ms` + `nonstream_ms`); every existing test that relied on 30 s / 60 s
/ 10 min defaults pins `[timeouts]`; `keepalive` events are unknown to strict typed
clients (a config `comment` fallback is a possible follow-up); the WIT record change
re-builds all guest plug-ins and makes pre-0.4.0 wasms `incompatible` until reinstalled;
client-side timers (SDK 600 s default, undici 300 s, Claude Code watchdog) cannot be fixed
by the router and are documented in `docs/usage.md`.

**Refs.** `spec/data-shapes.md` §2 (timeouts, validation, scope table, keepalive bytes),
§4 (`details.deadline`); `spec/provider-contract.md` (optional `timeout_ms`, validation
and clamp); `wit/provider.wit` (`record model`, `record manifest`); `config/default.toml`;
`crates/config/src/schema.rs`; `crates/ingress/src/{tool_loop.rs,surfaces.rs,images.rs}`;
`crates/provider-host/src/{invoke.rs,host_api.rs,bindings.rs}`;
`crates/translation/src/errors.rs`; `docs/usage.md` "Streaming keepalive and timeouts";
research `v04/research/r2-streaming-timeouts/report.md`; D59, D82, D100, D105, D147.

**Tests.** Per-format keepalive bytes and "none after the terminal frame"; headers
immediately with a silent upstream and no `first_event_ms` expiry; keepalives during
mid-stream and tool-round silence; `idle_ms` expiry → in-protocol error, no `[DONE]`;
keepalives are not a commit (failover still happens before the first content frame; all
attempts failing after headers → 200 + error event); upstream pings/comments/empty deltas
do not reset `first_event_ms` / `idle_ms`; `keepalive_ms = 0` disables; `total_ms = 0`
means no cap; 30-day clamp and negative rejection at the config level; per-entry
`timeout_ms` (tool `604_800_000` honoured, `0` = none, clamp); per-request headers
ignored by default and applied/clamped when enabled; client abort after a keepalive → 499
and no leaked ticker; response headers `text/event-stream`, `no-cache`,
`X-Accel-Buffering: no`, no `Content-Length`; non-stream attempt completing at 15 min and
failing at `nonstream_ms` with `deadline = nonstream_ms` in all three envelopes; existing
p2/p3/p5 timeout tests updated to pin `[timeouts]`.

---

### D269. Scale limits config, metrics and the pooling-allocator decision gated on the N=1000 benchmark

*2026-12-27*

**Decision.** `[limits]` gains `wasm_bytes_cache_mib = 128`,
`component_cache_max = 128`, `component_cache_bytes_mib = 256`, `precompiled_cache = true`,
`precompiled_cache_mib = 512`, `descriptor_sweep_interval_s = 300` (0 or 30..=86400),
`catalog_sync_concurrency = 4` (1..=64) and `wasm_pooling = false`; `0` means unlimited for
in-memory caches and disabled for intervals/precompiled cache; `[timeouts]` gains
`registry_sync_ms = 15000` (1000..=120000). `/metrics` adds
`atomic_router_{wasm_cache_bytes,wasm_cache_entries,component_cache_bytes,
component_cache_entries,component_evictions_total,component_compiles_total,
precompiled_cache_hits_total,precompiled_cache_misses_total,pool_instances_live}`.
The Wasmtime pooling allocator is off by default and ships only if
`scripts/bench-plugins.sh 1000 100` shows a clear p99 win with no virtual-address
blowup; otherwise it stays off and the numbers are documented. `max_instances` keeps its
meaning as the top-level admission limit. Target bounds: boot to `/readyz` with 1000
plugins ≤ 2 s, steady RSS after 100 hot plugins ≤ 350 MiB, warm p50 ≤ 1.1× single-plugin
baseline, cold p99 ≤ 50 ms (warm precompiled cache) / ≤ 1 s (cold), zero duplicate
compiles under 32 concurrent cold requests.

**Why.** Explicit bytes/count bounds make memory predictable; gauges answer “why is RSS
high” without a new admin op (which would change the op table); pooling's VA cost on macOS
must be measured, not assumed.

**Cost.** Seven new config keys and nine metric series to keep documented; benchmark must
run on a quiet machine; pooling stays a dormant knob if it loses.

**Refs.** `crates/config/src/schema.rs`, `config/default.toml`, `crates/control/src/ops.rs`,
`crates/admin-ui/src/lib.rs`, `scripts/bench-plugins.sh`,
`crates/atomic-router/tests/scale_plugins.rs`, `spec/data-shapes.md` §2/§12, D267, D268.

**Tests.** config defaults/bounds unit; `/metrics` gauge presence in `p30_plugin_scale`;
`scripts/bench-plugins.sh 1000 100` report numbers.

---

### D271. OAuth manager: discovery, DCR, PKCE, grants/flows storage, refresh rotation, callback security

*2026-12-27*

**Decision.** New crate `crates/oauth` (`atomic-router-oauth`) owns all OAuth in the host:
discovery (RFC 9728 protected-resource metadata → RFC 8414/OpenID authorization-server
metadata, issuer exact-match, `S256` required, PRM `resource` match), DCR (RFC 7591) when no
`client-id` is declared (reuse a stored grant's `client_id` per
`(plugin, issuer, redirect_uri)`), PKCE S256 (base64url of 64 random bytes; challenge
SHA-256), 32-byte state (single-use, exact lookup, unique partial index), authorization
code exchange, single-flight refresh per `(plugin_key, name)` with the rotated refresh
token persisted before return, RFC 7009 revocation on disconnect, device code (lazy poll
via status op, `slow_down` += 5 s) and client credentials. Endpoints: discovery defaults,
descriptor static overrides; https only (loopback http in tests), no redirects followed,
15 s timeout, 256 KiB body cap, discovery confined to the declared `resource` origin.
Storage: `oauth_grants` + `oauth_flows` (migration 0009), `oauth_grants` deleted by FK
cascade on plugin removal, pending flows pruned after 1 h at boot and on start, one pending
flow per `(plugin_key, name)`. Callback: `GET /oauth/callback` on the admin listener, no
bearer; validates `state` (pending, not expired) and `iss` when the AS advertises
`authorization_response_iss_parameter_supported` (exact match; mismatch → no token
request); `error=` → failed. Redirect URI defaults to
`http://127.0.0.1:<bound admin port>/oauth/callback` (`[oauth] redirect_uri` overrides,
https or loopback only); a changed bound port re-registers via DCR. Config `[oauth]
open_browser = true`, `flow_timeout_s = 600`, `refresh_skew_s = 60`,
`redirect_uri = ""`; `ATOMIC_ROUTER_NO_BROWSER=1` disables opening; the URL is always
returned/logged. Tokens live only in SQLite (0600 DB), never logged/returned/listed; the
guest sees only its own token through the settings snapshot (D270); `invalid_grant` /
`invalid_client` → `status='needs_reauth'` + Reconnect. Step-up `insufficient_scope` is
surfaced as an error with a Reconnect action (no auto step-up in v0.5, Q90).

**Why.** Per-plugin OAuth in every guest would duplicate PKCE/refresh/discovery and scatter
tokens in plugin data; host ownership gives one status, revoke and UI and keeps credentials
at the same posture as API keys.

**Cost.** ~800–900 LOC of OAuth client code + two tables; an unrecoverable refresh rotation
loss ends in reconnect; the callback is a public loopback route bound to state.

**Refs.** `crates/oauth/src/*`, `crates/store/migrations/0009_oauth.sql`,
`crates/admin-ui/src/lib.rs`, `crates/provider-host/src/lib.rs`,
`spec/security.md`, `docs/usage.md` `#17-oauth-connections`, D270.

**Tests.** `crates/oauth` unit (PKCE RFC 7636 vector, state/verifier lengths, authorize URL
encoding, discovery order, issuer/resource mismatch, DCR, callback parser, `slow_down`,
refresh single-flight rotation); `p29_oauth` integration.

### D280. OAuth implementation notes: remembered `oauth_configs` block, `%resource` WIT escape, client-auth from the remembered block

*2026-12-27*

**Decision.** While implementing D271 before S4's descriptor-snapshot column exists,
`crates/oauth` remembers the plugin's descriptor `oauth` JSON in a small `oauth_configs`
table added to migration `0009_oauth.sql` (written by `admin_plugin_oauth_start` after a
live `describe()` of the installed wasm), and `OauthManager` reads client auth / registration
endpoint from that block. The WIT field `resource` is written `%resource` (the keyword) and
serializes as `resource`, matching the D270 JSON view. `oauth_grants.client_secret` holds
the plain secret; the auth style comes from the remembered block (falls back to post).

**Why.** No descriptor JSON column exists before 0010, S1 owns `control/src/plugins.rs`,
and the oauth manager's public signature (`new`, `status`, `start`, …) is fixed by D271.

**Cost.** One extra table in 0009 and one `describe()` per `admin_plugin_oauth_start`;
integration may drop `oauth_configs` when 0010's descriptor snapshot is merged.

**Refs.** `crates/oauth/src/manager.rs`, `crates/control/src/oauth.rs`,
`crates/store/migrations/0009_oauth.sql`, `wit/provider.wit`.

**Tests.** `crates/oauth/tests/flows.rs`, `crates/atomic-router/tests/p29_oauth.rs`.

---

### D297. Host limits and budgets for 5,000-entry catalogs (64 MiB descriptor, 16 KiB schema cap, 30 s describe, 45 min sync, 120 s CPU, 512 MiB)

*2026-12-27*

**Decision.** The descriptor/validation caps and the global budgets change so the full
adapters fit with margin; **no WIT or contract change** — contract stays `0.4.0` (request/
descriptor shapes are unchanged; only numeric caps and host defaults change):

| knob | before | after | why (measured) |
| --- | --- | --- | --- |
| `MAX_DESCRIPTOR_BYTES` (`shared/src/validate.rs`) | 16 MiB | **64 MiB** (67,108,864) | monid projected 13.4 MiB mean / ~15.6 MiB 95% upper; fal ~4.65 MiB; aimlapi ~2.3–2.7 MiB; 64 MiB gives ≥4× headroom |
| `MAX_ENTRY_INPUT_SCHEMA_BYTES` (new) | — | **16,384 bytes** (16 KiB) of compact `input_schema` JSON | bounds one schema; enforced in `validate_entries` with an error naming the entry (`entries[i] (name): manifest.input_schema: at most 16384 bytes, got N`); providers compact to the same cap (D293) |
| `MAX_TAGS` / `MAX_TAG_CHARS` (new) | unbounded | **16 tags per entry, 64 chars per tag** | monid/fal already cap; error names the entry |
| `MAX_MODELS` / `MAX_ENTRIES` | 8,192 / 8,192 | unchanged | largest 5,300 (monid), 1,499 (fal), 1,348 (aimlapi), 625 models (openrouter); monid headroom 2,892 (~3–4 months; Q92) |
| `MAX_NAME_CHARS` / `MAX_PRICE_RULES` | 128 / 64 | unchanged | longest entry name ≤100 (D291), models ≤56; chat rows ≤ ~12 rules |
| `describe_ms` (boot config `[timeouts]`) | 5,000 | **30,000** | 5 MiB fal / 15 MiB monid snapshot parse + descriptor build in wasm must fit with margin |
| `sync_ms` (`[timeouts]`) | 180,000 | **2,700,000** (45 min) | aimlapi 500–730 s, fal ≤ ~345 s, openrouter ~17 s, monid first sync ~29.2 min (1.54× margin); steady-state monid incremental (D292) |
| `cpu_budget_ms` (`[limits]`) | 5,000 | **120,000** | every host call consumes an epoch tick (10 ms): aimlapi full sync ≈ 1,339 host calls, monid ≈ 5.3k |
| CPU tick arming (`provider-host/src/invoke.rs`) | `cpu_budget_ms` for every op | `max(cpu_budget_ms, op deadline)` for `describe` and `sync` (`describe_ms`/`sync_ms`), `cpu_budget_ms` for `install`/`invoke` | a 45-min guest sync or 30-s describe must not trap on the 120-s CPU tick budget; wall deadlines still bound |
| `memory_mib` (`[limits]`) | 256 | **512** | a 15–64 MiB descriptor + serde tree + WIT copy in wasm; guest `StoreLimits` stays `trap_on_grow_failure(true)` |

Defaults live in `config/default.toml` and `Config::default()` in `crates/config/src/schema.rs`
(kept equal; tests updated), documented in `spec/data-shapes.md` §2/§9 and
`docs/self-hosting.md`. `install_ms` stays 30,000; `catalog_sync_concurrency` stays 4;
`max_instances` stays 64 (a long sync holds one pooled instance up to 45 min — documented).

**Why.** Research measured every sequential sync against the old 180 s budget (aimlapi
490–720 s, fal 345 s, monid 26.5 min inspects) and describe/CPU 5 s against multi-MB
snapshots; host `make_store` armed the same 5 s CPU tick budget for describe/sync/invoke
alike, so raising `describe_ms` alone would still trap at 5 s. Sequential guest fetch is kept
(no WIT `http-fetch-many`), so the budget is the fix.

**Cost.** Up to 45-min first monid sync and 4 concurrent long syncs holding 4 of 64
instance permits; `cpu_budget_ms` 120 s loosens the per-invoke CPU bound (wall deadlines
unchanged).

**Refs.** D59, D82, D147, D223, D224, D248, D267, D269, D270; `crates/shared/src/validate.rs`,
`crates/config/src/schema.rs`, `config/default.toml`,
`crates/provider-host/src/invoke.rs`, `crates/provider-host/src/engine.rs`;
`spec/data-shapes.md` §2, §3, §9; `docs/self-hosting.md`.

**Tests.** `config::schema::tests` defaults (`describe_ms 30000`, `sync_ms 2700000`,
`cpu_budget_ms 120000`, `memory_mib 512`); `shared::validate` tests (64 MiB accepted,
entry `input_schema` 16,385 bytes rejected with the entry name, tags >16 or >64 chars
rejected with the entry name); `provider-host` test that describe/sync arm the op-deadline
CPU budget; `p13_release_version_consistency`/`p25_defaults_and_ops` fixtures updated;
`p30_plugin_scale` still passes with the new memory limit; live sync under budget per
provider (D303–D306).

---

### D300. OAuth correctness: oauth-kind settings do not block sync, connect wakes sync, non-blocking status with expiry, locked disconnect/start

*2026-12-27*

**Decision.** Fix every Blocker/High/Medium finding in the v06 host/OAuth research
(blocker + medium findings measured live; `atomic_mail_agentic` had `synced_at: 0`,
`entries: 0`, `missing_settings: ["oauth"]`; a grant expired 2026-12-27 09:27:47Z still
reported `connected`):

| Sev | File | Fix |
| --- | --- | --- |
| Blocker | `crates/catalog/src/refresh.rs` (`missing_required_settings` :64-75) | A required `kind: oauth` setting is **not** a missing setting for sync: oauth values are always `NULL` by design (token injected per call; a guest `sync()` with no token is a no-op ok). Keep oauth in the UI `missing_settings` list for onboarding (separate `oauth_required`/UI hint or unchanged list semantics — the sync gate skips oauth rows only). |
| Blocker | `crates/control/src/oauth.rs` | After OAuth `complete` (connected) and a connected `start`, call `wake_catalog_sync()` and mark the plugin due (`synced_at = 0` / `reset_plugin_synced`) so the guest `sync()` runs with the injected token; `admin_plugins_refresh` works regardless. |
| High | `ui` flicker | D307 (UI fix) + tests. |
| Med | `crates/oauth/src/manager.rs` `status()` :322-330 | Do not take the exclusive per-`(plugin_key,name)` lock unconditionally: read flow/grant unlocked first (single SQLite reads are atomic); take the lock only for a device-code poll due at `next_poll_at` (or a refresh attempt) and keep it short. Status polls must not queue behind a 15 s token exchange. |
| Med | `manager.rs` `status()` :360-378 | An expired access token must not read `connected`: when connected and `expires_at - now <= refresh_skew_ms`, either single-flight `refresh_grant` (bounded, when a refresh token/secret exists) and return the refreshed status, or return `expired` / `needs_reauth` with `last_error`; the UI shows a non-green badge. |
| Med | `manager.rs` :1435-1443, 1495-1504 + `provider-host/src/lib.rs` :258-267 | Transient refresh failure (network/5xx) persists a sanitized `last_error`; if the token is expired and no usable token exists, `status()` returns `needs_reauth`/`error` (not `connected`), grant kept only when a refresh path remains. |
| Med | `manager.rs` `disconnect()` :1343-1407 | Acquire the per-`(plugin_key,name)` lock around read/revoke/delete; re-read the grant under the lock so an in-flight `refresh_grant`/`finish_flow` cannot re-upsert after disconnect. |
| Med | `manager.rs` `status()` :337-357 | An expired pending flow must not hide a still-connected grant: fall through to the grant branch (report flow expiry separately) or clear/supersede the pending flow when a connected grant exists. |
| Low | `manager.rs` `start()` :483-704 | Take the per-`(plugin_key,name)` lock across delete-pending + DCR/insert so double-click/two tabs cannot double-create. |
| Low | `control/src/oauth.rs` `remember_plugin_oauth` :63-105 | Use the remembered `oauth_configs` block first (`load_block`/`oauth_config`), describe only when absent (now with `describe_ms` 30 s, D297); a failing describe of a 5k plugin must not fail `oauth/start`. |
| Low | `oauth/src/flow.rs` :258-262, `manager.rs` :1425-1430 | Missing `expires_in` on a refreshable grant defaults to a 1-hour expiry (so it refreshes); a token endpoint 401/`invalid_token` marks `needs_reauth`. |
| Low | `oauth/src/register.rs` :14-24 | Pass `client_auth` into `register_client` and register the matching `token_endpoint_auth_method` (or reject DCR with non-`none` client_auth when `client_id` is null). |
| Info | `parse_callback` duplicate keys | Reject duplicate `code`/`state` query keys (`invalid_request`); `+`-as-space stays. |

Already verified OK and kept: PKCE S256, state entropy/single-use/expiry/replay, RFC 9207
`iss`, callback Host allowlist, token non-leakage in JSON/logs, refresh single-flight with
rotation and 60 s skew, grant persistence (SQLite, file 0600, plaintext documented in
`spec/security.md`).

**Live verification plan (temp instance only, never the live DB — research B4):**
copy config with `[paths] managed_dir = "/tmp/ar-oauth-test"`, listener ports `0`, copy
`admin.token`/`plugins/`, SQLite backup via read-only `sqlite3 .backup`; then (1) baseline
reproduces `entries:0`/`missing_settings:["oauth"]`; (2) after fixes + wake: `synced_at>0`,
14 `mail_*` entries, `admin_plugin_oauth_status` log lines flat while the page is open;
(3) MCP `tools/call` `mail_list_agents` succeeds with injected token; (4) set
`expires_at=1000` in the copy DB → status reflects refresh/expiry, refresh rotates
`expires_at`, invoke succeeds; (5) authorization-code flow on the temp port: `pending` →
`connected` single transition, ≤ ~7 status log lines over 10 s, catalog repopulates;
(6) `DELETE /oauth` → `removed:true`, second `false`, `disconnected`, invoke → missing
oauth 400; reconnect works; (7) `mail_read_inbox` after connect records
`request_attempts.entry='mail_read_inbox'`, `kind='tool'` and analytics rollup; (8)
automated: `cargo test -p atomic-router-oauth`, `-p atomic-router-control`,
`missing_required_settings` oauth test, expired-grant status test, plus D307 UI tests.

**Why.** The host-owned OAuth path must work end to end: with the oauth gate the agentic
plugin never synced; the status/expiry/lock/disconnect bugs make Connect look connected when
it cannot invoke and can resurrect a disconnected grant.

**Cost.** OAuth `status()` may trigger a bounded refresh; connect does one extra catalog
sync.

**Refs.** D270, D271, D272, D280; `crates/oauth/src/{manager,flow,register}.rs`,
`crates/control/src/oauth.rs`, `crates/catalog/src/refresh.rs`,
`crates/provider-host/src/lib.rs`, `spec/security.md`, `spec/data-shapes.md` §2.

**Tests.** Above list; `crates/oauth/tests/flows.rs` extended (unlocked status during
refresh, expired grant, transient error `last_error`/`needs_reauth`, disconnect vs refresh
race, start lock, `expires_in` default, DCR `client_auth`); `p29_oauth` extended (connect
wakes sync, wake after complete); `missing_required_settings` unit test with an oauth
setting.

### D335. Remembered OAuth config (`oauth_configs`) stays fresh from the persisted descriptor snapshot

*2026-12-27*

**Decision.** `remember_plugin_oauth` (`crates/control/src/oauth.rs`) prefers the remembered
`oauth_configs` block and never re-describes the wasm when the stored descriptor snapshot
is available: it parses `plugins.descriptor_json`, re-remembers `descriptor.oauth` when it
differs from the remembered block, and clears it when the snapshot declares no `oauth`
block. `describe()` is the fallback only when the snapshot is absent and no remembered
block exists. `oauth/src/manager.rs` exposes `remembered_config()` for that read.

**Why.** D300 requires `oauth/start` to use the remembered block instead of re-describing
(describe budget, 5k plugins), but `admin_plugins_refresh` / catalog sync update
`descriptor_json` without touching `oauth_configs`; before this, a plugin whose endpoints
changed (even the p29 harness's `upstream_url` re-point) started flows against the stale
remembered endpoints. The snapshot is written by every install/refresh/sync, so deriving
`oauth_configs` from it keeps the cache truthful with no extra wasm execution.

**Cost.** One JSON parse of the plugin's descriptor snapshot per `oauth/start`; no
describe.

**Refs.** D270, D271, D300; `crates/control/src/oauth.rs`, `crates/oauth/src/manager.rs`,
`crates/catalog/src/ingest.rs` (`apply_descriptor` writes `descriptor_json`).

**Tests.** `p29_oauth` (install + `upstream_url` re-point + refresh then start reaches the
mock AS), `crates/oauth/tests/flows.rs`.

### D340. OAuth pending reconnect keeps the grant; `admin_plugin_oauth_cancel` is op 40

*2026-12-27*

**Decision.** `OauthManager::status()` reports an existing valid grant while a pending
flow is unexpired: `connected: true`, `status: "pending"`, grant fields and `flow` (an
expired-but-refreshable grant is refreshed single-flight first). `OauthManager::cancel()`
marks pending flows `cancelled` without touching the grant; it is exposed as
`admin_plugin_oauth_cancel` (`POST /plugins/{plugin_id}/oauth/cancel`, body `{}` →
`{cancelled: bool}`, idempotent) — admin ops 36–40, 40 total. The admin UI keeps Disconnect
available whenever `connected` and shows a Cancel button while a flow is pending, so a
misclicked Reconnect does not lock the control for `flow_timeout_s`.

**Why.** D300's pending branch returned before the grant branch, so a live grant turned
`connected: false` and hid Disconnect; there was no way to cancel a pending flow (rev-user
must-fix 4).

**Refs.** D271, D272, D300, D307; `crates/oauth/src/manager.rs`,
`crates/control/src/oauth.rs`, `crates/control/src/{lib,router}.rs`,
`ui/src/components/OauthSettingControl.tsx`; `spec/data-shapes.md` §6 ops 36–40,
`docs/usage.md` §17.

**Tests.** `p29_oauth::p29_oauth_pending_reconnect_keeps_the_grant_and_cancel_clears_the_flow`
(pending over grant reports connected; cancel restores connected; idempotent; cancel
without grant → disconnected); `OauthSettingControl.test.tsx` (pending-over-grant shows
Disconnect + Cancel, Cancel refetches); op-count/order updates in `p4_mcp_admin`,
`p18_api_fixes`, `p25_defaults_and_ops`.
