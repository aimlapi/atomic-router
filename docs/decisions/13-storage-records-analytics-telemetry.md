# Storage, request records, usage analytics, and telemetry

> Scope: storage and observability — SQLite schema, request/attempt records, costs, usage analytics, and telemetry.
>
> Part of the atomic-router ADR log — index: [`../decisions.md`](../decisions.md). ADR IDs are permanent addresses; the cluster is a filing location only.

---

### D20. One local database is the state; the admin API is the only writer

*2026-12-21*

**Decision.** Everything the router keeps lives in one local database (Q13 = B): providers,
provider keys, aliases, records. It is written only through the admin API — there is no
hand-edited config file. Boot settings (listen addresses, database path) come from flags/env
(Q32); the database engine is still open (Q33).

**Why.** One store, one writer, one source of truth: the admin API acts on the running router,
so a change is live without file-watching or reload semantics. Nothing to hand-edit or get
wrong on disk.

**Cost.** Richer admin surface to build first; a bootstrapping path still needs flags/env.
The database engine and schema are our problem now (Q33).

*Amended by D24:* the database is SQLite, and settings are dynamic — the operator sets them in
the database and they hot-swap; config files only declare defaults. *Amended by D33:* boot
settings come from one small file read once at start.

---

### D25. One request record per request, in SQLite, read through the admin API

*2026-12-21*

**Decision.** Every request writes one record to the SQLite database (Q12 = A): model,
provider, wire format, status, latency, tokens, cost (computed from the provider module's
prices), error. No prompt or response content. The operator reads records through the admin
API. Structured logs are not the record.

**Why.** One place for state and history (D20); cost is a column, not a log grep. No content
kept by default — prompts stay the client's business.

**Cost.** No search inside prompts or responses; the table grows and needs pruning (retention
is open). Budgets and rate limits were not answered — Q41.

---

### D55. `store` is the only module that touches SQLite; three writers go through it

*2026-12-23*

**Decision.** `store` owns the single SQLite connection (WAL, foreign keys on, one writer
connection serialized behind a mutex; schema version in `PRAGMA user_version`,
`crates/store/migrations/NNNN_*.sql`). Every write goes through `store`'s typed methods.
The writers are: **`control`** (operator configuration — plugin records, settings, aliases,
price edits), **`telemetry`** (append-only `requests` + `request_attempts` rows, sent over a
bounded channel and written by a writer task; a full channel drops the record — a request is
never blocked), and **`catalog`** (derived rows — models, entries, skills, FTS rows — rebuilt
from descriptors). Boot-time default-plugin install calls `control`'s install operation.
Provider modules never touch SQLite: `control` writes a plugin's declared default prices
from its descriptor.

**Why.** Invariant 6 ("`control` is the only writer") was contradicted by telemetry, the
search index, price defaults and boot installs.

**Cost.** All schema knowledge lives in one crate; `catalog` and `telemetry` depend on
`store` APIs.

---

### D68. Request records: one `requests` row per client request, one `request_attempts` row per attempt

*2026-12-23*

**Decision.** Boundary: a `requests` row is written for every client operation that reaches
a provider or runs a catalog tool — standardized API calls (chat, decision, audio,
embedding; one row per realtime WebSocket session) and MCP `tools/call` on a catalog entry.
`tools/list`, `search_tool`, skills and admin operations are not recorded. Columns (DDL in
`spec/data-shapes.md`): `id` UUIDv7 (also `X-Request-Id`), `started_at`/`finished_at` unix
ms, `kind`, `wire_format`, `model` (as requested), `status` ok|error|cancelled,
`http_status`, `latency_ms`, `tokens_in`/`tokens_out`/`cached_tokens_in`, `cost_usd`,
`error_code`, `error_message` (≤ 512 chars, no content), `attempts`, `tool_rounds`.
`request_attempts`: `id`, `request_id`, `attempt_index`, `kind` model|tool, `plugin_id`,
`provider_model`, `entry`, `status`, `http_status`, `latency_ms`, tokens, `cost_usd`,
`usage` JSON, `error_code`, `error_message`, `started_at`. Failover attempts, tool-resolution
model rounds and tool runs are all attempt rows on the same request. Retention:
`[telemetry] retention_days = 30` (0 = keep forever); pruning deletes older rows at boot and
every 24 h (attempts cascade). No prompt or response content is ever stored.

**Why.** "One record per request" had no identity, timestamp, cardinality or retention.

**Cost.** Two tables; the 30-day default loses long-term history unless raised.

---

### D81. Error model closed: last-failure-wins, lifecycle kinds, `code` rule, `total_ms` outcome

*2026-12-23*

**Decision.** `RouterError {kind, status, code, message, details?}`. For every
router-originated error `code = kind`; for `provider_error` `code` is the provider's
`provider-error.code` and `status` the provider's status, message unchanged. Kinds and
statuses (the complete closed set): `invalid_request` 400, `payload_too_large` 413,
`unsupported_media_type` 415, `unauthorized` 401, `unknown_model` 404, `not_found` 404,
`method_not_allowed` 405, `configuration_error` 400, `conflict` 409, `invalid_descriptor`
400, `invalid_skill` 400, `install_failed` 502, `overloaded` 503, `chain_exhausted` 502,
`timeout` 504, `wasm_trap` 502, `provider_error` (provider status), `internal` 500,
`cancelled` 499 (record only). Lifecycle kinds are admin-operation failures (REST: admin
envelope with HTTP status; MCP admin tool: `CallToolResult{isError:true}` with the same
JSON error text); a wrong-contract module is **not** an error kind — it persists a plugin
record with `status = 'incompatible'` and the install operation returns that record (D84).
`details` is an object: `configuration_error {plugin_id, setting}`, `invalid_request
{field?}`, `unknown_model {model, surface}`, `not_found {resource, id}`, `conflict
{mcp_name?|slug?}`, `invalid_descriptor`/`invalid_skill {errors: [string]}`,
`install_failed {stage: fetch|validate|describe|install}`, `overloaded {limit}`,
`timeout {deadline}`; omitted otherwise. `conflict` 409 means a unique catalog key already
belongs to another plugin: a registered `mcp_name` collision (D64) or a `slug` collision;
alias shadowing is legal (D72), so no alias case is in `conflict`.

**Terminal-failure rule (last-failure-wins), for every attempt loop that exhausts its
chain before commit.** The client receives the last attempt's failure in its own kind:
provider error → `provider_error`; attempt deadline (`first_event_ms` or the surface
deadline) → `timeout` 504; wasm trap / `cpu_budget` / memory → `wasm_trap` 502; missing
required setting (module `provider-error` with `status 400, code "missing_setting"`, message
`<setting>`) → `configuration_error` 400; `max_realtime_sessions` → `overloaded` 503;
module protocol failure (undecodable or schema-less result envelope) → `chain_exhausted`
502. `chain_exhausted` is used only when no more specific kind applies. A `total_ms` expiry
before commit is `timeout` 504 (`details {deadline: "total_ms"}`); after commit it is the
wire format's in-protocol error event with code `timeout` (D67). `idle_ms` expiry after
commit is an in-protocol error event with code `timeout`.

**Why.** `timeout` and `wasm_trap` had no producer under D56/§11, lifecycle codes were not
in the model, `code` was undefined and `total_ms` expiry had no outcome.

**Cost.** One mapping table; every loop owner (`ingress`, realtime handler) quotes this
rule verbatim.

---

### D89. Telemetry invariant bounded: a full queue drops the record and counts it

*2026-12-23*

**Decision.** Invariant 5 is qualified: every client request is handed to `telemetry`, which
writes it asynchronously through the bounded channel (`telemetry_queue = 1024`, D55); when
the channel is full the record is dropped so a request is never blocked. Each drop logs a
WARN (`telemetry: queue full, record dropped`, with the request id) and increments a
process-lifetime dropped counter reported in the daily retention log line.

**Why.** "Every client request is recorded" contradicted D55's documented silent drop.

**Cost.** At high burst rates records can be lost; the counter says how many.

---

### D105. Data-shape and admin clarifications

*2026-12-23*

**Decision.** Small rules settled so `spec/data-shapes.md` has no ambiguity (amends D68,
D72, D86 and D95 where they meet these cases):

- **`conflict` 409** covers: a registered `mcp_name` or plugin `slug` belonging to another
  plugin; two entries of one descriptor normalizing to the same `mcp_name` (validation
  requires unique `(kind, name)` and unique normalized `mcp_name` across the descriptor's
  entries); and an `mcp_name` normalizing to a reserved router name (`search_tool`,
  `admin_*`). Alias shadowing stays legal (D72).
- **`timeout.details.deadline`** is a closed vocabulary: one of the `[timeouts]` keys
  (`first_event_ms`, `idle_ms`, `total_ms`, `tool_run_ms`, `media_ms`, `decision_ms`,
  `audio_ms`, `embedding_ms`, `realtime_idle_s`, `realtime_max_s`).
- **`request_attempts.usage`** is always the JSON object `{"measures": {…}}` (the DDL
  comment matches D83's shape). **`request_attempts.kind`** is `model | tool | media` —
  an opaque entry run records its entry kind (`tool` or `media`).
- **Request aggregation**: `requests.tokens_in`/`tokens_out`/`cached_tokens_in`/`cost_usd`
  are the sums over its attempt rows; `attempts` is the number of attempt rows; `status`,
  `http_status`, `error_code` and `error_message` are the terminal outcome.
- **Dangling alias**: an alias whose target model disappears (remove/refresh) stays stored
  and resolves to `unknown_model` 404 until removed or re-pointed (setting a new alias
  still requires an existing canonical target).
- **`admin_records_list`**: order `started_at DESC, id DESC`; `before` is the cursor
  `"<started_at>:<id>"` (the last item of the previous page), exclusive under that order.
  **`limit`** out of range is clamped to its bounds (`admin_tools_search` 1..50,
  `admin_records_list` 1..500); non-integer → 400 `invalid_request`. The `plugin_id?`
  query filter of `admin_settings_list` accepts `plugins.id` or `plugins.plugin_key`, like
  every `{plugin_id}` path parameter.
- **Admin edge cases**: `admin_settings_set` on an undeclared setting name → 404
  `not_found`; `admin_plugins_refresh` on an `incompatible` plugin returns the record
  unchanged (200, no describe); refresh on an `error` plugin re-describes and on success
  sets `status = active` and clears `status_error` (D99).
- **Readiness line** `listening data=<addr> mcp=<addr> admin=<addr>` is logged once at
  the end of bootstrap, after `[plugins] default` install and the describe of active
  plugins; logs go to **stderr**; the host `log` import writes to the router's tracing
  log at the given level tagged with the calling plugin.
- **`entries.sort_price`** has a reader: `admin_tools_list` orders items by `sort_price`
  ascending, ties `mcp_name` ascending.
- **`not_found`** does not list "or tool": an unknown MCP tool name is JSON-RPC `-32602`
  (after the D99 retry); `not_found` covers routes, records, plugins, aliases, model rows,
  undeclared settings.
- **`overloaded` details** is `{limit: string}` with value `"max_realtime_sessions"`.
- **`mimeType` exception**: MCP content blocks in `atomic-router.opaque.response/v1` are
  passed through verbatim to `CallToolResult`, so `mimeType` keeps MCP's camelCase
  spelling — the sole exception to D95.
- **`#[admin_op]` description**: the annotated function's doc comment is the MCP tool
  `description` (required, non-empty).
- **`incompatible` sentinels**: `described_at = 0`, `hosts = '[]'`; the module is copied
  to `plugins/<slug>/module.wasm`, no data dir, no catalog rows, hook not run.
- **First-boot config path**: the embedded default is written at the effective config
  path (`--config <path>` if given, else `~/.atomic-router/config.toml`), parents created.
- **`incompatible.wasm` fixture** exercises the describe-string mismatch branch (D98).

**Why.** Review #3 N-8, N-11, N-12, N-13, N-14, N-16, N-17, N-18, N-19, N-21, N-24, N-25,
N-26, N-34, N-35, N-36, N-38, N-41.

**Cost.** One ADR of small clarifications; no shape grows.

---

### D198. Backup restore self-heal, effective plugin status in list/get, documented backup set

*2026-12-25*

**Decision.** (1) Boot self-heal: for every active plugin whose
`plugins/<slug>/module.wasm` is missing (e.g. a database restored without `plugins/`) the
router re-fetches the wasm from its recorded source id (`plugins.source_ref`/`id`, with
the same GitHub token and `ATOMIC_ROUTER_GITHUB_BASE_URL` rules as install) and
reinstalls it keeping settings and operator prices; a failed fetch/reinstall marks the
plugin `status = "error"` with `status_error` and logs a WARN, and boot continues. (2)
`admin_plugins_list` and `admin_plugins_get` share an effective status: an active row
whose `module.wasm` is missing on disk is reported `error` with the read error as
`status_error` (never `active` for an undescribable plugin); `admin_plugins_refresh` on a
missing/unreadable module marks the plugin error and returns the `Plugin` (200) instead of
a 500. (3) The backup set is `router.sqlite3` (SQLite `.backup` while running, or
stop-and-copy), `admin.token`, `config.toml` and `plugins/` (every `module.wasm` and
`data/`), restored while the router is stopped; a database-only restore is healed by (1)
when the network/recorded sources are available.

**Why.** A documented DB-only restore left all eight plugins with missing modules but
listed `active`, boot only logged a describe WARN, the list and single GET disagreed, and
refreshing returned 500; restored catalogs looked healthy while every call failed
`chain_exhausted`.

**Cost.** Boot may perform network fetches for missing GitHub modules (bounded by
`install_ms`; a dynamic plugin may also sync once after reinstall) and can take longer on
a DB-only restore; a missing module is surfaced as an error state instead of a silent
row.

**Refs.** D82, D147, D148, D199; `crates/control/src/plugins.rs`,
`crates/control/src/lib.rs`, `crates/atomic-router/src/lib.rs`;
`spec/data-shapes.md` §2 "Backup and restore" and §6 plugin ops.

**Tests.** `p17_missing_module_self_heals_from_recorded_source`,
`p17_missing_module_failed_refetch_marks_error_and_list_get_parity`.

---

### D230. Cheap Low findings: engine ticker, install rollback parity, records N+1, alias race; deferred items

*2026-12-25*

**Decision.** (L-1) `engine::build_engine` returns one process-wide `OnceLock<Engine>` and
starts one epoch ticker thread. (L-6) `install_bytes` snapshots the previous
record/catalog/module and restores it on a hook failure, matching
`install_source_locked`. (L-4) `records_list` fetches first attempt entries for all
MCP-tool records in one `first_attempt_entries` query instead of one `list_attempts` per
row. (L-5) `models.name` is recomputed from aliases inside the plugin install/refresh and
model-replace transactions. (L-7) the realtime pre-upgrade lazy refresh is wrapped in a
`first_event_ms` deadline. **Deferred:** L-2 (Switchyard encode errors are still swallowed
in `translation/src/chat.rs`; emitting an error frame changes stream-error semantics and
deserves its own change), L-3 (descriptor size still measured by one serialization pass;
no extra allocation reduction without changing the validate API), M-8 (guest helper
deduplication / `provider-jobs` split — large refactor, K-ux/next change), and the Nits
(tighten depth cap 4, telemetry writer redaction — K-ux owns `telemetry/src/writer.rs`).

**Why.** Safe, localized fixes with clear wins; deferred items are risky or owned
elsewhere.

**Cost.** Minimal.

**Refs.** `crates/provider-host/src/engine.rs`, `crates/control/src/lib.rs`,
`crates/control/src/records.rs`, `crates/store/src/{catalog,plugins,records,aliases}.rs`,
`crates/ingress/src/realtime.rs`.

**Tests.** `store::catalog::tests::replace_models_recomputes_aliases_in_the_same_transaction`,
existing engine/host and records suites.

---

### D250. Anonymous usage telemetry: vendor-neutral exporter, PostHog EU capture v1 default, opt-out with first-run notice, no secrets

*2026-12-26*

**Decision.** One anonymous snapshot per install per 24 h, `event =
"atomic_router.daily"`, schema `atomic_router.usage/1`, built as a vendor-neutral
serializer in a new host crate `atomic-router-telemetry-report` (package
`atomic-router-telemetry-report`). The snapshot is allowlist-only: `schema`, `$lib`,
`$lib_version`, `version`, `os`, `os_major`, `arch`, `run_mode`
(`service|foreground|cli`), `ci`, `install_age_days`, `window_h`, `uptime_h`, `requests`,
`requests_ok`, `requests_error`, `requests_by_kind`, `errors_by_code` (top 8 then
`other`), `attempts`, `plugins_installed`, `plugins_used`, `providers_configured`,
`surfaces`, `features` (booleans + `skills` count), `records`; zero counters are omitted;
no prompt, key, model name, plugin slug, endpoint path or user identifier is ever sent;
wire payload hard-capped at 2 KiB (lowest-priority buckets dropped in a fixed order).
Wire formats (`[telemetry] format`): `posthog-v1` (default — `POST
https://eu.i.posthog.com/i/v1/analytics/events`, `Authorization: Bearer <public token>`,
`{"created_at": …, "batch": [{"event", "uuid", "distinct_id", "timestamp",
"options": {"process_person_profile": false}, "properties"}]}`, `PostHog-Sdk-Info`,
`PostHog-Request-Id`, `PostHog-Attempt`, `PostHog-Request-Timestamp` headers),
`posthog-legacy` (`/batch/`, for self-hosted PostHog older than 2026-10-21), `otlp-json`
(OTLP `resourceLogs`/`logRecord` envelope with `signoz-ingestion-key` for a SigNoz OTLP
receiver) and `json` (the neutral envelope verbatim for a first-party collector). Config
(`[telemetry]`, extended): `retention_days = 30` (raw records, unchanged), `enabled =
true`, `endpoint = "https://eu.i.posthog.com/i/v1/analytics/events"`, `key = ""` (public
write-only `phc_…` token; empty = inactive, nothing sent, `TelemetryInfo.configured =
false`), `format = "posthog-v1"`, `interval_s = 86400` (`0` = disabled; a non-zero value
below 3600 is honoured as 3600), `timeout_s = 10`, `analytics_retention_days = 400`
(D251). Env overrides: `ATOMIC_ROUTER_TELEMETRY_ENDPOINT`, `ATOMIC_ROUTER_TELEMETRY_KEY`,
`ATOMIC_ROUTER_TELEMETRY_FORMAT`; kill switches `DO_NOT_TRACK=1`,
`ATOMIC_ROUTER_NO_TELEMETRY=1` and `enabled = false`. State: `<managed_dir>/telemetry.json`
(0600) `{schema, install_id (UUIDv4), created_at, notice_shown, last_attempt_at,
last_ok_at, last_status, pending}`; a pending snapshot is kept at most 7 days. Schedule:
own tokio task, first snapshot 5 min after boot when the install is older than 24 h (or
first run), then every `interval_s` ± 10 %; one retry on 408/429/5xx (max 2), then the
pending snapshot waits for the next day; the task never blocks boot or requests. First-run
notice (stderr at first boot, `install.sh`, one-time Admin UI card, `docs/privacy.md`)
names the one-command opt-out, `DO_NOT_TRACK` and the docs URL before the first send.
CLI: `atomic-router telemetry status|preview|send [--dry-run]|off|on|rotate-id|reset`
(`off`/`on` rewrite only `[telemetry] enabled` in the config file, preserving other keys
and comments). Admin ops 25–27: `admin_telemetry_info` (`GET /telemetry`),
`admin_telemetry_send` (`POST /telemetry/send`, body `{dry_run?: bool}` →
`{sent, status, preview?}`), `admin_telemetry_rotate_id` (`POST /telemetry/rotate_id`).
Admin UI: a Telemetry card on Settings (toggle, install id, preview payload, send test).
We have no PostHog project yet: `key` is empty today, so the shipped default sends
nothing until ops creates the EU project and sets the public `phc_…` token in
`config/default.toml` (or the release build). The pipeline is fully testable with `key`
set and `endpoint` pointed at a local mock server, and through `telemetry send --dry-run`.

**Why.** Maintainers need to know whether installs are alive and which version / OS /
surface is used, without touching user content. SigNoz at `signoz.aimlapi.com` is behind
Cloudflare Access (every path except `/mcp` answers 302 to `cloudflareaccess.com`) and
the Community edition has no ingestion keys, so it cannot take a public write-only key
today; PostHog EU Cloud capture v1 is ready now: the project token `phc_…` is designed to
be public (POST-only, write-only), the EU ingest host is `eu.i.posthog.com` (Frankfurt,
DPA, 12-month retention, IP discard), the free tier is 1M events/month (≈ 33k daily-active
installs at one event per day), and ingestion is plain HTTPS JSON. Keeping the payload
neutral and the wire a serializer lets the project switch to its own SigNoz OTLP endpoint
or any collector by config, without a release. Opt-out (not opt-in) matches Ollama, Go,
VS Code, Zed and `DO_NOT_TRACK`; the first-run notice before the first send and the
`preview` CLI keep it honest. Research: `r3-telemetry` (§0–§10).

**Cost.** A small, permanent network egress once a day (one HTTPS POST, ≤ 2 KiB) and an
opt-out default users must trust; PostHog becomes a data processor (EU region, no PII);
the token is not available yet (a release-config step); four serializers to keep tested.

**Refs.** `spec/data-shapes.md` §2 `[telemetry]`, §6 telemetry ops, §7 (payload schema,
wire formats); `docs/privacy.md`; `crates/telemetry-report/`;
`crates/atomic-router/src/main.rs` (CLI); `crates/config/src/schema.rs`;
`docs/usage.md` "Telemetry"; `docs/self-hosting.md`; research
`v04/research/r3-telemetry/report.md`.

**Tests.** Serializer unit tests: allowlist (unknown fields dropped), 2 KiB cap and
drop order, zero-counter omission, schema version constant, each of the four wire
formats as golden JSON (PostHog v1 headers + body, legacy `/batch/`, OTLP `resourceLogs`,
neutral). State tests: install id created once with 0600, pending expiry at 7 days,
rotate-id yields a new id. Scheduler tests with paused time: first snapshot after 5 min
only when install age > 24 h; interval honoured (`0` = off); `DO_NOT_TRACK=1`,
`ATOMIC_ROUTER_NO_TELEMETRY=1` and `enabled = false` produce zero HTTP requests; empty
`key` → `configured: false` and no request; env overrides win over the file. Integration
against a local mock HTTP server: 200 sent and `last_ok_at` set, 400 dropped, 429/500
retried and kept pending, timeout 10 s. Admin/MCP parity for the three ops and
`telemetry send --dry-run` prints the exact bytes without sending.

---

### D251. User usage analytics: SQLite-native hourly rollups, covering indexes, structured query op (REST + MCP + CSV), read-only reader, retention, percentiles

*2026-12-26*

**Decision.** Analytics is computed inside the existing SQLite database (no DuckDB,
DataFusion or external service). Migration `0005_analytics.sql` adds two hourly rollup
tables `analytics_requests_hourly` and `analytics_attempts_hourly` (`WITHOUT ROWID,
STRICT`; hour key `YYYY-MM-DDTHH:00Z`; dims `model|kind|wire_format|status|error_code`
and `kind|plugin_id|provider_model|entry|status|error_code|request_kind`; sums of
requests, errors, tokens, `cost_nanos` (integer nano-USD = `ROUND(cost_usd * 1e9)`),
latency sum/max, attempts, tool rounds) plus the raw covering indexes
`requests_analytics_model(model, started_at, status, kind, cost_usd, tokens_in,
tokens_out, cached_tokens_in)` (replacing `requests_model`) and
`request_attempts_analytics_provider(kind, plugin_id, started_at, provider_model, entry,
cost_usd, tokens_in, tokens_out, cached_tokens_in, status, request_id)`, and backfills
the rollups from existing rows in the same migration. The rollups are upserted inside the
same transaction as the request/attempt insert (one upsert per distinct dimension
combination; `latency_ms_max = MAX(...)`, `requests` counted once per distinct
`(hour, dims)` per request on the attempts rollup). Raw retention (`[telemetry]
retention_days = 30`) is unchanged and does not cascade to the rollups; they are pruned
by `[telemetry] analytics_retention_days = 400` (`0` = keep forever), independently.
Analytics reads run on a dedicated **read-only WAL reader connection**
(`Connection::open_with_flags(SQLITE_OPEN_READ_ONLY)`, `PRAGMA query_only=ON`,
`busy_timeout`) behind its own mutex, never the single writer; a progress handler aborts
a query at 3 s → `timeout`. One admin op, the 28th: REST `GET /api/v1/admin/analytics`
(query args; `?format=csv` or `Accept: text/csv` → RFC 4180 CSV attachment
`analytics.csv`, capped 50,000 rows) and MCP `admin_analytics_query` — one structured
query builder from whitelisted args, no raw SQL: `source` (`requests`|`attempts`),
`range` (`24h|7d|30d|90d|all`, default 30d), `from`/`to` (RFC 3339 or unix ms, half-open
`[from, to)`, UTC), `bucket` (`none|hour|day|week|month`), `group_by` (comma-separated,
≤ 2 dims: requests `model,kind,status,wire_format,error_code`; attempts
`plugin_id,provider_model,entry,kind,status,error_code,request_kind`), `order_by` (a
metric name; default `bucket_start asc` with a bucket, else `cost_usd desc`), `order`,
`limit` 1..=500 (default 100), `percentiles` (`p50,p95,p99`, opt-in), and equality /
comma-list filters `model, kind, request_kind, status, wire_format, error_code,
plugin_id, provider_model, entry`. Response (flat rows, canonical metric set always
returned): `{source, from, to, from_ms, to_ms, bucket, group_by, currency: "USD",
totals{requests, errors, error_rate, tokens_in, tokens_out, cached_tokens_in, cost_usd,
latency_ms_avg, latency_ms_max}, rows[…same metrics + bucket_start + dims…], row_count,
truncated, generated_at}`; `totals` is always over the whole filtered range independent
of `limit`; `error_rate = errors / requests` (6 dp); `cost_usd = sum(cost_nanos)/1e9`
(9 dp). `source = attempts` adds `attempts` and `requests = COUNT(DISTINCT request_id)`.
Attribution: requests from `requests` (one row per client operation, `cost_usd` = sum of
its attempts), provider/tool from `request_attempts` (`plugin_id`, `provider_model`,
`entry`); the two are never summed into one total (`Σ requests.cost_usd == Σ
attempts.cost_usd`). Percentiles are opt-in and run on the raw `requests` table via
SQLite's `percentile(latency_ms, P)` with `LIBSQLITE3_FLAGS=-DSQLITE_ENABLE_PERCENTILE`
(compile flag only, no new crate); the fallback is a per-connection Rust aggregate, not a
window-function query. Admin UI `/analytics`: KPI cards, hand-rolled Solid SVG charts
(`--chart-1..6`), breakdown tabs (model, provider, provider model, tool/media, kind),
filters, CSV link — composed only from the ported UI kit (D252).

**Why.** The data is already in SQLite (`requests`, `request_attempts`), and the volume
is one developer's machine. Measured on a synthetic 1M-request / 1.5M-attempt database:
rollup queries 0.02–0.17 ms; raw covering-index `GROUP BY model` 49 ms (was 869 ms
without `ANALYZE` + index); provider grouping 69 ms vs 692 ms table scan; `percentile()`
p95 over 1M rows 0.87 s (window-function equivalent 2.4 s); DuckDB would add 29–52 MB of
static libraries plus 10–18 MB for `sqlite_scanner` and buys nothing at this scale.
Ingest-time upserts are exact by construction (no watermark, no drift, ≈ 50 µs per
request) and the 30-day raw retention no longer bounds history: 400-day hourly rollups
keep spend visible after raw rows are pruned. Summing `REAL` cost drifts
(4301.99999999991 in the benchmark), so the rollups store nano-USD integers; a separate
read-only connection keeps a 1-second scan off the writer's `Mutex<Connection>`.
Research: `r4-user-analytics` (§3–§6).

**Cost.** Two wide covering indexes added ≈ 142 MB at 1M/1.5M rows; percentiles and
sub-hour detail are limited to the raw window (30 days); distinct `requests` for the
`attempts` source aggregated from hourly rows can over-count a request whose attempts
span two hours (documented); one extra SQLite compile flag; migration 0005 backfill runs
once (≈ 2 s at 1M rows).

**Refs.** `spec/data-shapes.md` §1 (DDL 0005, rollups), §6 (op 28, args, response, CSV,
errors), §9; `crates/store/migrations/0005_analytics.sql`; `crates/store/src/analytics.rs`;
`crates/control/src/analytics.rs`; `docs/usage.md` "Usage analytics"; research
`v04/research/r4-user-analytics/report.md`.

**Tests.** Rollup correctness against raw aggregates (seeded random requests with
failover/tool attempts, every dimension, hour/day/week/month buckets); invariants
(`Σ requests.cost_usd == Σ attempts.cost_usd`, sum of rows == totals when not truncated,
attempts `requests` ≤ requests); migration backfill equals raw aggregates and prune
keeps rollups / deletes by the rollup cutoff; query-builder unit table (unknown dim →
400 `invalid_request` `details.field = "group_by"`, third dim rejected, ISO/unix-ms
parsing, `range` shorthand, half-open bounds, UTC day edges 23:59:59.999 and 00:00,
Monday week start, every `order_by` asc/desc, limit clamp, `truncated`, totals
independent of limit/order); percentiles match a Rust nearest-rank reference and are
absent unless requested; REST↔MCP parity, 401 without token, CSV content type /
disposition / CRLF / header / `Accept: text/csv`, invalid args 400, 3 s deadline →
`timeout`; concurrency: a request insert during an analytics read commits without
`SQLITE_BUSY`; UI vitest for chart path building and table sort mapping.

---

### D255. Anonymous telemetry without SigNoz or PostHog: first-party collector design, GitHub-native interim baseline; implementation deferred from v0.4.0

*2026-12-26*

**Decision.** Anonymous usage telemetry is **design-only in v0.4.0**: nothing is
implemented or wired and v0.4.0 sends **nothing** — no `crates/telemetry-report` crate, no
usage keys in `[telemetry]` (`enabled`, `endpoint`, `key`, `format`, `interval_s`,
`timeout_s`), no default endpoint, no `telemetry.json`, no background sender, no CLI
`telemetry …` subcommand, no admin ops and no Telemetry card; `config/default.toml`
`[telemetry]` keeps only `retention_days = 30` (raw records) and
`analytics_retention_days = 400` (usage rollups, D251). This supersedes the
PostHog-EU-default, wire-transport/vendor and v0.4.0-implementation parts of D250; D250's
neutral `atomic_router.usage/1` envelope, allowlist/no-PII rules, 2 KiB cap, zero-counter
omission, opt-out + first-run-notice ethics, 7-day pending/retry shape and state/CLI
design stay as the planned contract.

*Planned transport.* HTTPS `POST` JSON to a company-owned, write-only **first-party
collector**: first choice `https://api.aimlapi.com/v1/oss/telemetry` — a new route in the
existing Express backend (`api.aimlapi.com` is public, Cloudflare-fronted, no Cloudflare
Access); fallback with the same contract `https://telemetry.aimlapi.com/v1/ping` — a
Cloudflare Worker on the aimlapi.com zone writing to Workers Analytics Engine / D1 / R2.
Request headers: `Content-Type: application/json`, `User-Agent: atomic-router/<version>`,
`Authorization: Bearer <public write token>`, `X-Atomic-Router-Event-Id: <uuidv7>`
(idempotency; retries reuse it). Reply `202 Accepted`, empty body, < 50 ms; `401` wrong
token, `413` body > 8 KiB, `429` rate-limited; the client treats anything but 2xx as a
failed attempt. Server contract: Cloudflare WAF rate-limit rule on the path (e.g.
10 req/s/IP, 200 rps), closed-schema allowlist parse (unknown fields ignored, any
`schema` starting `atomic_router.usage/` accepted), Event-Id dedupe 24 h, store raw JSON
plus extracted columns in a Postgres table `oss_telemetry_events` (or NDJSON in object
storage), hash the source IP with a daily salt (or discard it), retain 400 days.
**Public write token**: `arw_<hex>`, *not a secret* — it sits in the source/binary, can
only write (the server never reads it back), is rotatable server-side (old token accepted
for a window while a new default ships in the next release), is overridable by
`[telemetry] key` / env, and is baked later via `option_env!`/config at release; today no
token exists and none is baked.

*Planned payload.* `atomic_router.usage/1` — the flat neutral document of
`research/telemetry-options/report.md` §6.3: `schema`, `event` (`atomic_router.daily`),
`snapshot_at`, `install_id` (random UUIDv4), `app_version`, `os`, `os_major`, `arch`,
`run_mode` (`service|foreground|cli`), `ci`, `install_age_days`, `window_h`, `uptime_h`,
`requests`, `requests_ok`, `requests_error`, `requests_by_kind`, `errors_by_code` (top 8
by count then `other`, closed error codes), `attempts`, `plugins_installed`,
`plugins_used`, `providers_configured`, `surfaces`, `features` (booleans + `skills`
count), `records`. Only non-zero counters; allowlist only; deterministic key order; hard
cap 2 KiB client-side (drop order: `errors_by_code` extras → `requests_by_kind` extras →
`features` → `surfaces`) and 8 KiB at the server; first snapshot `window_h` = hours since
install capped at 24, sent at least 5 min after first boot; `ci` = CI env detected;
**never** `provider_slug`, model names, plugin names/slugs, prompts/responses, keys,
paths, hostnames, usernames, emails or request ids.

*Planned scheduling and failure rules.* One snapshot per install per 24 h ± 10 % jitter,
in its own tokio task + bounded channel, never on the request path; one in-flight request;
`timeout_s = 10`; at most 2 attempts in a day (one retry after 5 s), then stop; 2xx = ok;
408/429/5xx keep the single `pending` snapshot (≤ 7 days old, newer replaces older);
other 4xx drop and record `last_status`; any 3xx (a Cloudflare Access login interstitial)
→ failure `access_interstitial` (do not follow more than once); DNS/TLS/proxy error is
silent (`debug` log only); after 5 consecutive failed days back off to at most one attempt
every 7 days; `endpoint = ""` and no baked default → inactive (no state file, no timer, no
notice); opt-out clears `pending` immediately and re-enable waits for the next window; any
response body is ignored (status only). Opt-out + notice: default on once shipped, notice
before the first send (stderr at first boot, `install.sh`, README, `docs/privacy.md`),
disabled by `DO_NOT_TRACK=1`, `ATOMIC_ROUTER_NO_TELEMETRY=1`, `[telemetry] enabled =
false`, `interval_s = 0` or `atomic-router telemetry off`. Controller: AI/ML API
(legitimate interest, product improvement only — no ads, no sale, no cross-site tracking);
the Worker is Cloudflare as processor under its DPA; privacy contact privacy@aimlapi.com.

*Zero-infra interim baseline* (needs no endpoint and no client code; ships and stays
regardless; no personal data): (1) GitHub release asset download counts per OS/arch and
version plus shields.io badges, committed as a periodic snapshot by an Actions cron via a
`telemetry/github-downloads.jsonl` file that also records the 14-day traffic API
(clones/views/referrers/paths — the API only ever shows the last 14 days, so the cron must
run at least weekly; needs push access) — measured 2026-12-26: 748 asset downloads (40
binaries, 676 wasm plugin fetches, 13 `install.sh`), 5 releases, 484 clones / 103 unique /
2 views in the window; counts are requests, not installs or people; (2)
`.github/DISCUSSION_TEMPLATE/show-and-tell.yml` "Share your setup" discussion plus a pinned
reaction poll "Which surfaces do you use?" (existing show-and-tell/polls categories), and
an optional setup issue form carrying `atomic-router diagnostics export` output; (3)
optional one-line best-effort Abacus ping in `install.sh`
(`curl -fsS -m 3 https://abacus.jasoncameron.dev/hit/aimlapi-atomic-router/install-<version>-<os>-<arch> || true`,
gated on `DO_NOT_TRACK` / `ATOMIC_ROUTER_NO_ANALYTICS`, read daily by cron into the repo)
— a third-party individual-run integer counter with no DPA, removable with one env var;
the binary's default must not depend on any counter.

*Config keys reserved for the future implementation* (absent from `config/default.toml`,
`TelemetryConfig` and validation in v0.4.0 — documented in the `spec/data-shapes.md` §2
planned subsection): `[telemetry] enabled = true`, `endpoint` (first-party
`https://api.aimlapi.com/v1/oss/telemetry`), `key` (public write token `arw_…`), `format`
(`json` default — the neutral document verbatim to the first-party collector; `otlp-json`,
`posthog-v1`, `posthog-legacy` as future serializers), `interval_s = 86400` (`0` =
disabled, minimum honoured 3600), `timeout_s = 10`; env overrides
`ATOMIC_ROUTER_TELEMETRY_ENDPOINT/KEY/FORMAT`; kill switches `DO_NOT_TRACK=1`,
`ATOMIC_ROUTER_NO_TELEMETRY=1`; state `<managed_dir>/telemetry.json` (0600) `{schema,
install_id (UUIDv4), created_at, notice_shown, last_attempt_at, last_ok_at, last_status,
pending}`; planned (not counted in the 25 implemented ops) admin ops
`admin_telemetry_info` (`GET /telemetry`), `admin_telemetry_send` (`POST /telemetry/send`),
`admin_telemetry_rotate_id` (`POST /telemetry/rotate_id`); CLI `atomic-router telemetry
status|preview|send [--dry-run]|off|on|rotate-id|reset`. *Later switch path — config only,
no code change once the neutral serializer exists:* SigNoz = Cloudflare Access Bypass
policy + WAF rate limit for `/otlp/*` on `signoz.aimlapi.com`, SigNoz gateway (Enterprise)
with an ingestion key (per-signal daily/per-second caps, 12-month expiry) →
`format = "otlp-json"`, `endpoint = "https://signoz.aimlapi.com/otlp/v1/logs"`,
`key = "<ingestion key>"`; PostHog EU = project token `phc_…`, `format = "posthog-v1"`,
`process_person_profile: false`, 12-month retention, client-IP discard.

**Why.** SigNoz at `signoz.aimlapi.com` is behind Cloudflare Access (every path except
`/mcp` answers 302) and has no public ingestion key, and there is no PostHog project or
token, so D250's defaults are unusable today. A dead client or a dependency on an
unaccounted third-party service would be less honest than shipping no telemetry: v0.4.0
sends nothing and says so, while the design is complete. The first-party collector is
company-owned (our uptime, retention and DPA), speaks the neutral wire SigNoz/PostHog
would receive, and can be deployed after the release without a client rewrite; the
GitHub-native baseline answers installs by OS/arch/version today with zero code and no
privacy question. Research: `v04/research/telemetry-options/report.md` §0, §1, §3, §6–§8.

**Cost.** No egress in v0.4.0; later a small ops task (backend route or Worker + WAF rule
+ token) and the three target serializers to build and test; `docs/privacy.md` is a
design/plan page until the client ships; the GitHub traffic API needs push access and a
14-day window; the optional Abacus counter is run by an individual, with no DPA, and can
be inflated by anyone.

**Refs.** `docs/decisions.md` D250; `docs/privacy.md`; `spec/data-shapes.md` §2 (planned
subsection), §6 (25 ops), §9; `config/default.toml`; `crates/config/src/schema.rs`;
`docs/usage.md` §16; `docs/self-hosting.md`; `docs/architecture.md`; `spec/security.md`;
`spec/implementation-plan.md`; `README.md`; `llms.txt`; `skills/**`; research
`v04/research/telemetry-options/report.md`; `plans/v04-plan.md`.

**Tests.** v0.4.0: `cargo test -p atomic-router-config` (`[telemetry]` is only
`retention_days` + `analytics_retention_days`; the six usage keys are rejected as unknown
until they are added); `cargo test -p atomic-router --test workspace_deps` (27 members,
no `telemetry-report`). When the client lands, D250's test list applies plus the
first-party wire (`json` default), `Authorization: Bearer` +
`X-Atomic-Router-Event-Id` headers, 202/401/413/429 handling, `access_interstitial` on a
3xx HTML interstitial, the 8 KiB server cap and the Abacus installer ping.

---

### D298. Host storage/ingest scale fixes: timeout columns inside the refresh transaction, hash-only snapshot validity, conditional boot FTS rebuild, WAL bounding

*2026-12-27*

**Decision.** Fix the measured ingest/storage costs before 5k-entry catalogs are written and
swept:

1. **Timeout columns in the refresh transaction** (`crates/catalog/src/ingest.rs` :434-443,
   `crates/store/src/plugins.rs` `apply_plugin_refresh`): write `models.timeout_ms` and
   `entries.timeout_ms` inside the same SQLite transaction as the row insert (or drop the
   out-of-transaction per-row `set_*_timeout_ms` autocommits) — today 2×N autocommit
   `UPDATE`s at `synchronous=FULL` ≈ 10k fsyncs per ingest at 5k entries.
2. **`snapshot_valid` hash-only** (`crates/control/src/plugins.rs` :2668-2696): compare the
   stored `descriptor_hash` against `sha256(descriptor_json)` (and the wasm sha) without
   re-parsing the whole 20–40 MB JSON on every 300 s sweep; parse only when the hash
   check fails or rows are rebuilt.
3. **Conditional boot FTS rebuild** (`crates/store/src/catalog.rs` :808-837,
   `crates/atomic-router/src/lib.rs` :85): add a migration with a `meta` key (e.g.
   `fts_schema_version`) set by writers and bumped only on an FTS schema change; rebuild the
   `entries_fts` table at boot only when the stored version differs from the current one or
   the FTS row count differs from `entries` (D219 incremental maintenance keeps it in sync
   otherwise). Normal restarts skip re-tokenizing all schemas. (Amends D104/Q58.)
4. **WAL bounding** (`crates/store/src/db.rs` :71-72): set `PRAGMA journal_size_limit =
   67108864` (64 MiB) on open and run `PRAGMA wal_checkpoint(TRUNCATE)` after a catalog
   ingest transaction commits (best-effort, outside the write lock); a full refresh writes
   entries + FTS + `descriptor_json` (tens of MB) so the WAL must not grow without bound.

**Why.** Measured: ~10k fsyncs after each big ingest; a 40 MB JSON parse+hash every 5 min
per plugin; a full FTS re-tokenization of 5k schemas at every boot; a growing WAL
(6.9 MB already on the small live router). All four make 5k catalogs unusable without being
part of the catalog design.

**Cost.** One migration (`fts_schema_version` meta row); a post-commit checkpoint adds a
short WAL truncate after syncs.

**Refs.** D55, D104, D219, D268; `crates/catalog/src/ingest.rs`,
`crates/store/src/{plugins,catalog,db}.rs`, `crates/control/src/plugins.rs`,
`crates/atomic-router/src/lib.rs`.

**Tests.** `store`/`catalog` tests: refresh writes timeout columns in one transaction (no
per-row update calls), `snapshot_valid` true without JSON parse when the hash matches and
false on mismatch, boot FTS rebuild skipped when the version/count match and run when
changed, `journal_size_limit` set; `p30_plugin_scale` still passes; a timed ingest of 5k
entries records the before/after in the stream report.

### D342. Descriptor timeout digest adds per-row hashes (D298 amendment)

*2026-12-27*

**Decision.** `CatalogTimeoutDigest` adds `model_timeout_hash` and `entry_timeout_hash`:
an order-independent `wrapping_add` of FNV-1a 64 hashes over each row's
`(surface|declared_name, timeout_ms)` / `(kind|local_name, timeout_ms)`
(`store::timeout_row_hash`), computed identically from the descriptor
(`catalog::ingest::descriptor_timeout_digest`) and the stored catalog
(`Db::catalog_timeout_digest`). The D298 unchanged-snapshot fast path compares the full
digest, so permuted/swapped per-row timeouts no longer match.

**Why.** The previous count/non-null-count/sum digest treated two rows whose timeouts were
swapped (or any permutation) as unchanged and skipped the repair (adversarial m6).

**Refs.** D298; `crates/store/src/catalog.rs`, `crates/catalog/src/ingest.rs`.

**Tests.** `store::catalog` digest test (swapped model/entry timeouts change the digest);
existing catalog timeout-digest repair tests.
