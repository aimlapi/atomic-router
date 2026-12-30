# atomic-router — Architecture

*Consolidated 2026-12-21 from decisions D1–D53; updated 2026-12-27 to D1–D281. The record is
this document, [`decisions.md`](./decisions.md) (a generated index of the cluster files in
[`decisions/`](./decisions/)) and the shapes in
[`spec/`](../spec/README.md); the Mermaid diagrams are a best-effort reading aid kept up to
date (D51). Citations: `D<n>` is an entry in `docs/decisions/` (indexed by `decisions.md`), `Q<n>` a row in
[`spec/open-questions.md`](../spec/open-questions.md); terms are in
[`spec/glossary.md`](../spec/glossary.md).*

## 0. The shape in one sentence

One process on one developer's machine (D10): **three listeners** — the standardized-API data
plane, the MCP plane, the admin API (D46) — one **SQLite** database (D20, D24) and one
**Wasmtime** host for provider plugins (D3); **two faces to agents** — standardized APIs and
an MCP server (D26, D27).

## 1. Layers and contracts (the reading aid)

| Layer / file | Answers |
| --- | --- |
| [`spec/L0-context.md`](../spec/L0-context.md) | Who talks to the router, and what it talks to. |
| [`spec/L1-containers.md`](../spec/L1-containers.md) | What runs: the process, its planes, plugins, local state. |
| [`spec/L2-components.md`](../spec/L2-components.md) | The modules inside the binary, their edges and invariants. |
| [`spec/L3-flows/`](../spec/L3-flows/README.md) | One sequence diagram per flow. |
| [`spec/L4-tech.md`](../spec/L4-tech.md) | Wire formats, surfaces, routes, stack and versions. |
| [`spec/provider-contract.md`](../spec/provider-contract.md) | The WIT world, descriptor and normalized payloads (D57, D58). |
| [`spec/data-shapes.md`](../spec/data-shapes.md) | SQLite DDL, boot config, data-plane routes, admin shapes, errors, MCP, pricing, records, defaults (D62–D71, D81–D105, D147–D258). |
| [`spec/security.md`](../spec/security.md) | Threat model and security posture (D69). |
| [`spec/implementation-plan.md`](../spec/implementation-plan.md) | Workspace, phases, test plan, verification (D78). |
| [`spec/glossary.md`](../spec/glossary.md) | The code's names (D54). |

## 2. Context (L0)

Coding agents and SDK clients speak **standardized APIs** or **MCP** to the router; the
operator uses the **admin HTTP API** or the **MCP admin tools**; upstream providers are
reached in their own wire format through provider modules. No router-specific protocol is
required of any client. Diagram: [`spec/L0-context.md`](../spec/L0-context.md).

## 3. Containers (L1)

- **`atomic-router`** — one binary, one process. Three listeners on `127.0.0.1`: the **data
  plane** (standardized APIs, default 8787), the **MCP plane** (Streamable HTTP at `/mcp`,
  8788) and the **admin API** (REST under `/api/v1/admin` plus the embedded admin UI SPA,
  8789) (D46, D71, D76, D131, D132). Every listener also answers `/healthz` and `/readyz`
  (no auth); the admin listener serves `/metrics` (D136). Inside: the provider host
  (Wasmtime), the SQLite database (0600 with its `-wal`/`-shm` sidecars, D135), the boot
  settings. The managed tree is private: 0700 dirs, 0600 files (config, token, `run.json`,
  database, modules, plugin `/data`, logs, `updates/state.json`; `umask(0o077)`, D199). Four
  background tasks run after readiness: the **update loop** (checks `[update] repo`
  releases, downloads + verifies a minisign-signed tarball into
  `<managed_dir>/updates/<version>/`, stages it, refreshes installed plugins from the old
  tag when `update_plugins`, and on `POST /update/apply` drains and restarts by exit 75
  under a service supervisor or `execv` in the foreground, D247, D257); the **catalog sync
  loop** (`catalog_check_interval_s`, D147; due-time, bounded by `catalog_sync_concurrency`,
  D268); the **registry sync loop** (`[registries] sync_interval_s`, D261); the **plugin
  update loop** (`[update] plugin_check_interval_s`, D265); the **descriptor sweep**
  (`descriptor_sweep_interval_s`, D268); the daily **raw retention prune** (D68); and
  the **analytics rollup prune** (boot + daily, D251); none blocks boot. A usage-telemetry
  task is planned, not in v0.5.0 (D255). A
  busy listener port
  falls back to an OS-assigned port on the same host and the readiness line on stderr
  prints the actual addresses (`listening data=<addr> mcp=<addr> admin=<addr>`);
  `--data-addr`/`--mcp-addr`/`--admin-addr` override one run (D180). Boot records the
  actual bound addresses in `<managed_dir>/run.json` (0600, removed on clean shutdown,
  D196). `atomic-router service install|status|start|stop|restart|uninstall` manages a
  login service (macOS LaunchAgent with a per-config-path label, install-time HOME/`Umask
  0077`, idempotent install / Linux systemd user unit, logs in `~/.atomic-router/logs/`
  0700/0600, D182, D197); `status` reads `run.json` + `/healthz`; `atomic-router connect`
  reads `run.json` and prints the client connection summary (D192, D196).
- **Provider modules (plugins)** — `*.wasm` components, one per provider. A plugin is the
  whole connector and the catalog entry, and the **only** extension point (D23). Installed
  from a GitHub release asset, a local `.wasm` file or a plugin registry (D31, D40, D77,
  D261, D263). This repository ships the `aimlapi` plugin; the other seven plugins
  (openrouter, fal, monid, hirebase, atomic-mail-agentic, jev, jobs) live in the default
  registry repo `aimlapi/atomic-router-plugins`
  (v0.2.0, contract 0.4.0, vendored SDK + WIT, D260–D262, D273).
- **Plugin registries** — a registry is a GitHub repo with a `registry.json` index
  (schema 1: per-entry `version`, `contract`, `min_router_version`, `asset`, `sha256`,
  `size_bytes`, `dependencies`) and the release assets it describes (D261); the default
  is `github:aimlapi/atomic-router-plugins`. Trust is the GitHub owner plus the index
  `sha256` verified before install (no minisign on the index in v1, Q89). Cached with
  `ETag`, synced on `[registries] sync_interval_s`; offline installs use the last good
  index. Registry plugins update from the index; `github:` plugins fall back to
  `/releases/latest` (D265, D266).
- **OAuth manager** — `crates/oauth` / `atomic-router-oauth` (D271): host-owned OAuth 2.1
  for plugins that declare a `kind: "oauth"` setting and a descriptor `oauth` block —
  discovery (RFC 9728 → RFC 8414/OIDC), DCR (RFC 7591), PKCE S256, `state`/`iss`
  validation, loopback callback `GET /oauth/callback` on the admin listener, device code,
  client credentials, single-flight refresh with rotation, revocation. Grants in
  `oauth_grants`; the access token is injected into the settings snapshot
  (`get_setting("oauth")`).
- **Clients** — coding agents, apps, MCP clients; all over the loopback by default, any
  key accepted (D15) unless opt-in `[auth] data_tokens` is set (D136); REST admin requests
  carry the bearer token (D69, D79; constant-time, rotatable live, D136).
- **Upstream providers** — reached by the modules in the provider's own wire format.
- **Local state** — one SQLite database (D20, D24) and the managed directory
  `~/.atomic-router/` (config, database, admin token, `plugins/<slug>/{module.wasm,data/}`,
  reserved `models/`) (D71).

## 4. Components and invariants (L2)

| Component | Owns | Never does |
| --- | --- | --- |
| `ingress` | data-plane listeners, the route table and wire-format detection (D76), request id, the system-prompt injection (D129), the failover attempt loop and wire/content commit points (D56, D248), the tool-resolution loop (D61) and the configurable catalog tool merge into chat `tools` (D88, D140), spend-budget enforcement (D141), `/v1/models` including pricing/aliases (D141), error encoding | provider calls directly, policy, business logic |
| `mcp` | the MCP plane (`rmcp`, Streamable HTTP, revision 2026-07-28): `tools/list`/`tools/call` for opaque entries, `search_tool` (D70), admin tools (D63), skills (D41), `instructions` (D47) | bytes, wire formats, translation |
| `routing` | pure policy: `plan(surface, model_name)` applies aliases (D72, D91) and returns the ordered target chain by `sort_price` (D62) | bytes, wire formats, attempt outcomes, I/O |
| `translation` | Switchyard codecs (the only importer): client wire format ↔ router-owned normalized JSON (D75); error mapping; tool-call extraction/injection; `inject_system_prompt` (D129); catalog merge modes and matching rule, prompt-token estimate (D140); `extensions` (D60, D88, D103) | network, policy, wasm |
| `provider_host` | wasm lifecycle, the generic `invoke`, streams, realtime sessions, deadlines and cancellation (D59), sandbox and budgets (D31), settings snapshots (D73, D102) incl. the injected `oauth` access token (D270); bounded `WasmCache`/`ComponentCache` LRUs and single-flight off-thread `compile_async`, Wasmtime precompiled cache under `<managed_dir>/cache/wasmtime`, optional pooling allocator (`pool.rs`, D267, D269); `compile_async`/`cache_stats` | wire formats, routing policy |
| `catalog` | models by canonical name with chain data and aliases; tools/media entries, skills, setting descriptors; the FTS5 search index; refresh (admin and lazy) | serving requests, routing policy |
| `control` | the 40 operator operations over `/api/v1/admin` and the MCP admin tools, generated from one annotated Rust function each (D37, D63); plugins, settings, aliases, models, tools, records (filters, counts, CSV export, budget expose — D141), update (4), analytics (1) and plugin updates (4), registries (6), OAuth (5) ops (D247, D251, D261, D266, D272); telemetry ops are planned (D255) | the data path |
| `oauth` | host-managed OAuth (`crates/oauth`, D271): discovery (RFC 9728/8414), DCR (7591), PKCE S256 + state + `iss`, token/device/client-credentials flows, single-flight refresh with rotation, revocation, browser opener (`open`, `ATOMIC_ROUTER_NO_BROWSER=1`); `oauth_grants`/`oauth_flows`/`oauth_configs` tables; callback route on the admin listener (ops 36–40 in `control`) | wire formats, routing |
| `update` | self-update: GitHub release check (stable web redirect / prerelease REST list with ETag), target-triple asset match, minisign Ed25519 verification of `SHA256SUMS`, staged download + `--version` check, apply/restart (exit 75 vs `execv`), crash-loop guard, post-update default-plugin refresh (`[update] update_plugins`, aimlapi-only; `DEFAULT_PROVIDER_ASSETS`, D247, D260); the plugin-update loop lives in `control::plugin_updates` (D265, D266) | the data path, routing policy |
| `admin_ui` | the embedded admin SPA (`ui/dist` built from `ui/` with SolidJS + Vite + TypeScript + Tailwind v4, committed and `include_dir!`-ed, D131) and the admin-listener dispatch: `/api/v1/admin/*` → `control`, every other path → the SPA with its cache headers (D132) | API logic, data |
| `telemetry` | request and attempt records in `store`, cost computation (D62), retention (D68), hourly analytics rollup upserts in the insert transaction (D251); asynchronous, never blocks a request | blocking a request |
| `config` | the boot settings file, read once at start (D33, D45, D71) | owning runtime state |
| `store` | the single SQLite writer connection and schema, plus the dedicated read-only WAL reader connection for analytics queries (D251); the only module that touches the database (D55) | business logic |

Invariants — the boundaries that must not leak:

1. **Only `translation` imports Switchyard** (`switchyard-protocol` + `-translation`, D75).
   It decodes client wire formats into the router-owned normalized JSON and encodes back
   (D2, D13). The wasm boundary is one generic `invoke` with JSON payload envelopes (D57).
2. **Only `provider_host` imports Wasmtime.** No wasm type crosses into the data plane (D3).
3. **`routing` is policy, not transport.** It reads `catalog` facts (names, aliases, prices)
   and returns the ordered chain of targets; it never sees bytes, wire formats or attempt
   outcomes. The caller (`ingress`) drives the attempts (D56).
4. **The wasm boundary is opaque JSON envelopes, with one exception**: the realtime surface
   carries OpenAI Realtime event JSON verbatim (D58). No other wire format crosses.
5. **Every client request is handed to `telemetry`** — one `requests` row per client
   operation that reaches a provider or runs a catalog tool, one `request_attempts` row per
   attempt (D68; realtime: per attempted target, D100); the bounded queue drops a record when full (never blocks a request) and
   counts/logs the drop (D55, D89).
6. **`store` is the only module that touches SQLite** (D55). Writes go through it from
   `control` (operator configuration), `telemetry` (append-only records, async) and
   `catalog` (derived rows and the FTS index); boot provisioning calls `control`.
  Catalog snapshots are `schema_version: 2` (D292); OAuth connect wakes the catalog sync
  (D300); admin tools/plugin responses are paged/summarised (D299); ingest writes timeout
  columns in one transaction, snapshot validity is hash-only, boot FTS rebuild is
  conditional and the WAL is bounded (D298).
7. **The router is transparent** (D16, D60, D88, D103, D129): no policy validation, no rewriting;
   it parses only what routing and translation need (`model`, the surface's fields, tool
   calls when resolving), preserves unknown **top-level** client fields in `extensions`
   and re-emits them on the response to that request (the response always encodes into the
   client's wire format; nested unknowns are dropped), merges catalog entries into a chat
   request's `tools` (D88; `[tools] merge = "matching"|"all"|"off"` and `merge_max`, D140, D147), prepends the configured system-prompt instruction as the first
   system message (D129), enforces the opt-in spend cap (D141), and returns the provider's
  error or success translated into the client's wire format.
8. **The MCP surface is a peer of the HTTP API** (D27): tool calls resolve through `catalog`
   and go to `provider_host`; admin tools call `control`; `search_tool` reads `catalog`.
   Standardized models are not MCP tools in v1 (D74).
9. **`provider_host` owns invocation lifecycles** — deadlines, cancellation, CPU/memory
   budgets; `ingress` owns the failover and tool-resolution loops (D56, D59, D61).
10. **Plugin modules never touch SQLite or the managed directory outside `/data`**; their
    only host capabilities are the WIT `host-api` imports and the WASI clocks/random and
    single filesystem preopen (D57, D85).
11. **The admin listener is API-first**: `/api/v1/admin/*` goes to `control` unchanged
    (bearer, 40 ops, JSON 404/405 envelopes); all other paths are served from the embedded
    `ui/dist` (`/assets/*` immutable, `index.html` no-cache). Any committed `ui/dist` file
    (e.g. `/fonts/*`, the Inter OFL notice) is served by its relative path before the
    `index.html` fallback. Unknown `/api/...` paths stay JSON 404 and are never swallowed
    by the SPA fallback; static files need no auth (D131, D132, D256).

Diagram: [`spec/L2-components.md`](../spec/L2-components.md).

## 5. Provider modules — the plugin contract

Full contract: [`spec/provider-contract.md`](../spec/provider-contract.md) (D57, D58).

### 5.1 The boundary

A module is a WebAssembly component typed by the WIT world `provider-world` in package
`atomic-router:provider@0.4.0` (`wit/provider.wit`, D111, D147, D148, D257). It exports
**`describe()`**, **`install()`**, **`sync()`** and **`invoke(call)`** (an `async func`) and
imports `host-api` (`get-setting`, `http-fetch`, `http-stream`, `ws-connect`, `call-plugin`, `log`,
`now-ms`) plus WASI clocks, random and filesystem (D85). `invocation` is `{surface, model?, entry?, payload, inbound?}`: `payload`
is a UTF-8 JSON envelope and `inbound` is the optional host-created client→module
`stream<list<u8>>` (realtime only, `none` for other surfaces). `invoke` returns `call-result`
— `complete(list<u8>)`, `%stream(stream<list<u8>>)` or `session(session-handle)` with
`session-handle.outbound` only (realtime) — or `provider-error{status, code, message}`.
**Addressing rule**
(D90): for a model surface `surface` is the surface and `model` the declared name, `entry`
is none; for an opaque entry `surface = entry.kind` (`tool` | `media`), `entry =
manifest.name` (plugin-local, never the `mcp_name`), `model` is none, and the payload is the
full `atomic-router.opaque.request/v1` envelope including `schema`. The host accepts only
components typed by `atomic-router:provider@0.4.0` exactly whose `describe().contract`
equals `"atomic-router:provider@0.4.0"` (D84, D147, D257); another version is persisted as
a plugin record `status = 'incompatible'` with an actionable `status_error` and skipped
(a 0.2.0 wasm cannot type-check the positional `timeout-ms` record change, D248, D257).

### 5.2 What a module declares

`describe()` returns the descriptor: **models** (declared name, surface, capabilities from
the closed set `streaming|tools|vision|reasoning|audio_in|audio_out`, price), **entries**
(kind `tool` | `media`; manifest `name`, `description`, `input_schema`, `output_schema?`,
`tags`, `price`), **skills** (`name`, `description`, files), **settings** (`name`, `kind` ∈ `string|secret|bool|number|url|oauth`,
`required`, `default?`, `description?`), **hosts** (outbound allowlist),
**dependencies** (≤ 16 plugin ids, D148), **catalog_ttl_s** (seconds; 0 = static, D147)
and an optional **`oauth`** block (`oauth-config`: flow, scopes, resource, endpoints,
client auth, D270).
`catalog` is built from these declarations. **Catalogs are dynamic by default** (D147,
supersedes D119's static models): `describe()` returns the static descriptor plus the
plugin's last persisted `/data` snapshot; `sync()` pulls the provider's live list and
rewrites the snapshot atomically; `catalog_ttl_s > 0` makes the host call `sync()` after
install, on `admin_plugins_refresh`, on a setting change (the background loop is woken
immediately, D185) and from the background loop when the TTL expires; while a required
setting is unset the host skips `sync()` and the plugin stays due with `missing_settings`
listing it (D184). An
account allowlist is still not consulted at ingestion — a declared model the key cannot
use surfaces as the upstream error on the request and its record; operator aliases rename
names. Full catalogs (D290–D293): every upstream model is a `Model` row on its surface and
  every media model/tool is its own `Entry` with its own compacted `input_schema` (≤ 16 KiB)
  and listed price plus authoritative `usd`; the snapshot is `schema_version: 2`. Caps: ≤
  8192 models, ≤ 8192 entries, ≤ 16 KiB entry schema, ≤ 16 tags (≤ 64 chars), ≤ 64 MiB
  descriptor JSON (`shared::validate`, D297).

### 5.3 Installing, updating, refreshing

- **Ids and install sources (D263).** Primary `https://github.com/<org>/<repo>/releases/download/<tag>/<asset>`
  (the router fetches that release asset, a compiled `.wasm` component, D31) and
  `file:/abs/path.wasm` (local → `local:<stem>`, D40, D77); aliases
  `github:<org>/<repo>:<tag>:<asset>` and `/abs/path.wasm`; `releases/latest/download/<asset>`
  resolves and pins the latest tag at install; `registry:<id>` / `registry:<o>/<r>:<id>`
  resolves an index entry's `version`/`asset` to a derived `github:<registry repo>:<asset>`
  and verifies its `sha256`/`size_bytes` (D261). Tags are exact. Every source error
  carries `details.hint`/`example`/`docs` (D264). Key `github:<org>/<repo>:<asset>` /
  `local:<stem>`; one installed version per key (D39). `replace` on install removes an
  installed plugin and moves its settings, operator prices and `/data` to the new key.
- **Install = fetch + validate + resolve dependencies + describe + copy + record + hook +
  sync.** Validate the component type, call `describe()`, validate the descriptor
  (`invalid_descriptor` / `invalid_skill` roll back; wrong contract persists
  `status = 'incompatible'`, D84), resolve and install missing dependencies first (D148:
  recursive, per-plugin atomic; a dependency failure rolls the dependent back with
  `install_failed` `stage = "dependency"`), copy to `plugins/<slug>/module.wasm`, write
  record (`active`, `described_at`, `dependencies`, `catalog_ttl_s`), settings descriptors
  and catalog rows in one transaction, call `install()` once (it sees the install request's
  `settings` values if given, else declared defaults on a fresh install, D87, D107), then
  for `catalog_ttl_s > 0` mark the plugin due (`synced_at = 0`) and wake the background
  sync loop instead of blocking the install on `sync()` (D216); `admin_plugins_refresh`
  remains the blocking `sync()` → re-describe path; sync failure keeps the pre-sync
  catalog, sets `sync_error` and leaves the plugin active; a failing hook rolls the
  install back (D48, D77). Each plugin gets a private data directory
  `plugins/<slug>/data/`, the only WASI preopen (`/data`); dynamic plugins keep their JSON
  catalog snapshot there.
- **Update** = reinstall under the same key with a new tag: replace record/module, keep the
  data directory, child rows, setting values and operator price edits (D80); rollback is
  reinstalling the old tag, and a failing `install()` hook on update restores the previous
  record, module and catalog rows (D99). Plugin updates (D265, D266): the registry index
  (one ETag conditional GET) or the GitHub `/releases/latest` fallback offers a newer
  version when the contract matches exactly and `min_router_version <= current`; manual
  apply only via ops 26–29 (`admin_plugins_updates`, `_updates_check`, `_update`,
  `_update_all`, dependency-first, the last with pre-flight describe and rollback);
  `Plugin.update` shows the cached candidate; `enabled = false` disables the loop and
  check/apply.
- **Tool names** (D64, D86): GitHub `<org>_<repo>__<asset>__<tool>`, local
  `local_<stem>__<tool>`; lowercase `[a-z0-9_-]`, over 64 chars → `raw[..55] + "_" +
  sha256_hex(raw)[..8]` where `raw` is the normalized name before truncation. Truncation may
  drop `__`; collisions are caught by the `mcp_name` UNIQUE key (`conflict` 409). Router-owned
  names (`search_tool`, `admin_*`) are reserved.
- **Refresh** (D49, D77, D86, D99, D147, D184, D185): install/reinstall,
  `admin_plugins_refresh` (which also `sync()`s a dynamic plugin), a setting change on a
  dynamic plugin (resets `synced_at = 0` and wakes the background loop through a `Notify`),
  the background `catalog_sync_loop` when a `catalog_ttl_s` expires (every
  `catalog_check_interval_s = 60`, single flight; `0` disables the loop and the wake), or
  lazily on a model or tool lookup miss (once per plugin whose `described_at` is older than
  `refresh_min_interval_ms = 10000`, single flight, retry once; `tools/list` and
  `search_tool` never refresh, and lazy refresh reads the snapshot only). A sync with a
  required setting unset is a no-op that leaves the plugin due and lists the setting in
  `missing_settings`; the admin `Plugin` JSON also carries `models_count` and
  `entries_count` (D184). Describe failure
  — trap, timeout or validation — sets `status = 'error'` with `status_error` and keeps
  the last good catalog and `described_at`; an admin refresh returns 200 `Plugin` with
  `status = 'error'` on a describe trap/timeout, and 400 `invalid_descriptor` /
  `invalid_skill` (409 `conflict`) on validation failure (D99, D108, D109). A `sync()`
  failure keeps the snapshot and `status = active` and sets `sync_error`.
- **Remove** is guarded (D148): 409 `conflict` with `details.dependents` when installed
  plugins declare the dependency, unless `force=true`.

### 5.4 Sandbox

Default-deny WASI: clocks, random and one filesystem preopen `/data` → the plugin data
directory (world includes `wasi:clocks`, `wasi:random`, `wasi:filesystem`, D85); no env, no
stdio, no sockets. Outbound HTTP and WebSocket only through the host calls (`http-fetch`,
`ws-connect`), the target host matching the descriptor's `hosts` allowlist (a bare
entry matches any scheme and any port unless one is given; a scheme-qualified
`http://`/`https://`/`ws://`/`wss://host[:port]` entry requires that scheme, D225; port =
exact when given). A plugin may call only its declared
dependencies through `call-plugin` (D148): the host checks the declared id, the
dependency's installed state and catalog entry/model, runs the nested invoke in the
dependency's own sandbox (settings, hosts, `/data`, budgets) with the dependency's surface
deadline capped by the outer deadline, a depth limit of 8, and records a nested attempt on
the caller's request. Every `describe()`, `install()` and `invoke()`
runs with a cumulative `cpu_budget_ms = 120000` (120 s; `describe()`/`sync()` arm `max(cpu_budget_ms, deadline)`, D297) on Wasmtime epochs (one absolute count per
store, never refilled per streamed item or realtime event — D224; structured abort) and
`memory_mib = 512` linear memory per instance with `table_elements = memory_mib × 1024`,
instances 16, tables 16, memories 8 and trap-on-grow-failure (D223), bounded by
`describe_ms` / `install_ms` (one install operation incl. the GitHub fetch, D109) / the
surface deadline (D82). Host-side caps: stream channels hold 64 chunks with backpressure,
a nested `call-plugin` stream is collected up to 64 MiB (`provider_error {502,
stream_overflow}`), `http-fetch` response bodies are capped at 64 MiB while reading, and
guest `log` messages at 8 KiB (D223).
`max_instances = 64` is the global cap on concurrently executing instances across plugins;
extra invocations wait in one global FIFO queue (queue wait counts only against `total_ms`; a realtime open is the exception: `first_event_ms` starts at the invoke call and includes queue wait, D100)
and `max_realtime_sessions = 16` sessions pin an instance each (boot validation:
`max_realtime_sessions <= max_instances`, D101) — the 17th gets 503 `overloaded` before
upgrade (D31, D59, D82). The 64 × 512 MiB arithmetic (32 GiB) is a linear-memory ceiling,
not an enforced aggregate RSS cap; host-side buffers are bounded separately (D223).

## 6. Surfaces — two faces to agents (D26, D27)

### 6.1 Standardized APIs (the spec adopted exactly; routes in D76)

| Surface | Spec | Route(s) |
| --- | --- | --- |
| LLM chat | OpenAI Chat Completions · OpenAI Responses · Anthropic Messages (Switchyard, D2) | `POST /v1/chat/completions`, `/v1/responses`, `/v1/messages` |
| Realtime | **OpenAI Realtime** — one client-facing protocol; the module adapts Gemini Live / GPT-Live (D42, D44, D58) | `GET /v1/realtime?model=` (WebSocket) |
| Decision models | Typesafe Decisions API (`model` + `state` + typed `questions` → `choice`, `confidence`, `probabilities`) — a surface only, never a judge (D11, D17, D92) | `POST /v1/decisions` |
| Audio (TTS / STT) | OpenAI audio spec | `POST /v1/audio/speech`, `/v1/audio/transcriptions` |
| Embeddings | OpenAI embeddings API, served by provider modules that declare an `embedding` model (D36, D70) | `POST /v1/embeddings` |
| Images | OpenAI Images shape mapped onto a catalog `media` entry (e.g. `image_generate`; D143) | `POST /v1/images/generations` |
| Models | `/v1/models` listing of canonical model names (OpenAI shape; Anthropic shape iff the request carries the `anthropic-version` or `x-api-key` header — presence, any value) (D36, D76, D120) | `GET /v1/models` |

Amazon Bedrock Converse is a Switchyard format but not a client route in v1 (D76). Chat
bodies validate the wire format's obvious required fields locally (`messages`; Responses
`input` — a chat-shaped body sent to `/v1/responses` is a local 400 naming `input` and
`/v1/chat/completions`; Anthropic `messages` + `max_tokens`, D143) while unknown top-level
fields still travel in `extensions`. Detail: [`spec/data-shapes.md`](../spec/data-shapes.md) §5.

### 6.2 Opaque surfaces (no spec → MCP tools)

Tools and media (image, video, music/audio, OCR) have no spec and none is invented (D26):
each is an opaque entry routed **synchronously, single request in → single response out**
(D66); the provider module encapsulates every multi-step exchange (uploads, ids, polls)
within the surface deadline (`tool_run_ms` for `surface = tool`, `media_ms` for `surface =
media`). The manifest becomes the MCP tool definition under the registered composite name
(D30, D64). Catalogs are dynamic by default (D147): a plugin's `sync()` pulls the
provider's live list (fal 1,497 per-model entries + 2 helpers, aimlapi 448 models + 1,348
entries, openrouter 625 models + 133 entries, monid 5,300 entries + 9 embedding models, Atomic
Mail's 14 MCP tools, Jev's models) into a `/data`
snapshot that `describe()` returns. Plugins compose: `provider-hirebase` (D130, D172) bundles
sixteen `hirebase_*` tools over Hirebase's live job index; `provider-atomic-mail-agentic`
(D273, D301) wraps the hosted Atomic Mail MCP over OAuth; `provider-jev` (D150) serves TypeSafe System One on the
decision surface; the `provider-jobs` combo (D151) depends on those three and exposes the
`jobs_*` workflow tools plus the `jobs` skill (interview → profile → resume → estimate →
search → match → contacts → send) — the Jobs API workflow (D151, superseding D130's skill
and the removed D128 plugin).

### 6.3 The MCP server (Streamable HTTP, D32, D75)

- **Revision 2026-07-28**, stateless Streamable HTTP at `/mcp` on the MCP listener, `rmcp`
  3.17.0, any key (D15). Capabilities: tools (`listChanged: false` in v1), resources, the
  `io.modelcontextprotocol/skills` extension. The `Host` header is checked against the
  allowlist derived from `listen.mcp` + `[mcp] allowed_hosts` (loopback always; any IP
  literal on a wildcard bind; logged at boot; others 403, D135). Streamable HTTP requests
  must send `Accept: application/json, text/event-stream` on `POST /mcp` (missing → 406
  `Not Acceptable: Client must accept both application/json and text/event-stream`).
- **MCP tools**: every opaque entry (tools, media) plus `search_tool` and the 40 admin
  tools (any-key unless `[mcp] require_token = true`, D79, D211). `tools/list` order is
  `search_tool`, then the 40 admin tools sorted by name, then catalog entries by
  `mcp_name`, paginated 100 (cursor = last tool name; D204). `GET /mcp` is 405 `Allow:
  POST`; `initialize` negotiates `2025-11-25` (also when offered `2026-07-28`).
  Standardized models are not MCP tools in v1 (D74).
- **`search_tool(query, limit?)`** — full-text search in SQLite FTS5 (OR of prefix terms
  for 4+ char tokens and exact phrases for shorter tokens, after dropping stopwords/1-char
  words; ranked known-price entries first, then weighted `bm25` with name/tags over
  description, `sort_price`, `mcp_name`; zero results add a `hint`; D70, D104, D204,
  D242); each result
  carries the entry's effective `price` and `sort_price` (D143); semantic search and the
  local embedding model are deferred (D70).
- **Admin tools** — `admin_<resource>_<verb>`, every admin operation with its REST route
  from the same annotated Rust function (D37, D63); they ride the MCP plane (any-key by
  default, D79, or gated by `[mcp] require_token = true` + `[auth] data_tokens`, D211) —
  anything reaching `/mcp` can call all of them. `admin_settings_list {"reveal": true}`
  returns plaintext secrets only with the admin bearer on the MCP request or `[mcp]
  reveal_secrets = true`; otherwise the values stay masked `"••••"` (D135).
- **Skills** — Agent Skills (`SKILL.md`) over the MCP Skills extension
  (`io.modelcontextprotocol/skills`, SEP-2640): `skills/list`, `skills/get`,
  `resources/read` (D41). A skill's URI is its `SKILL.md` URI
  `skill://<owner>/<skill>/SKILL.md`; `skills/get` takes that URI (or the short
  `skill://<skill>/SKILL.md` when one owner has the skill, D137), and `skills/list` /
  `skills/get` return rmcp 3.17's `Skill {uri, frontmatter{name,description}, resources}`
  shape with file resources at `skill://<owner>/<skill>/<path>` (D113). The router bundles
  four skills ≤ 64 KiB (D212, D238) (`atomic-router`, `atomic-router-plugins`, `atomic-router-security`,
  `add-a-plugin`, D153); plugins bundle theirs in the descriptor (`jobs` on the jobs combo,
  `hirebase`, `monid`, `atomic-mail-agentic`, D65, D151, D301). The
  `instructions` field points agents at the router's skills (D47) and carries one static
  sentence naming `admin_update_info` (D247). An available or staged update is surfaced
  in three places only while it exists: `_meta["io.atomic-router/update"]` on successful
  `tools/call` results, a top-level `update` object in the `search_tool` and
  `admin_connect_info` JSON text, and the four `admin_update_*` tools (D247).
  `tools/call` resolves a
  registered `mcp_name`, then a provider-qualified `<short>:<local_name>` (e.g.
  `fal:fal_fal-ai_flux_schnell`), then an unambiguous declared plugin-local tool name; ambiguity
  lists priced-first candidates and a resolvable example, unknown names suggest the
  closest (D137, D201).
- **System-prompt injection** (D129): with `[system_prompt] enabled` (the default),
  `ingress` prepends a short router instruction as the first system message of every chat
  request — the MCP endpoint (derived from the bound `[listen].mcp` listener, wildcard
  hosts mapped to loopback, port 0 to its bound port), the bundled skills and `search_tool`; `text` and `mcp_url` override it, `enabled = false` disables it. It is
  idempotent (prefix check on the first system message), present once in every tool-loop
  round, and absent from decisions, embeddings, audio and realtime.
- **Catalog tool merge modes** (D88, D140): every chat request merges catalog entries into
  its normalized `tools` as `{name, description, parameters}` unless client-declared (same
  name shadows), in `mcp_name` order, capped at `[tools] merge_max = 32` (0 = uncapped,
  D205).
  `[tools] merge = "matching"` (default since D147) merges only entries whose tag or
  plugin-local-name words equal a whole request word (3+ chars, stopwords dropped; simple
  plural `s`; D205); `all` merges all entries; `off` adds none; the count added is
  `X-Atomic-Router-Merged-Tools`. The response record stores
  an estimated prompt breakdown (`router_prompt`, `merged_tools`, `client`;
  `ceil(serialized JSON chars / 4)`, not tokenizer counts) exposed on record detail/list
  and in CSV. Measured: ~5,441 prompt tokens with fal + test plugin installed (10 entries), 2,188 with
  aimlapi+openrouter, 77 with openrouter alone (`[tools] merge = "off"`).
- **Spend budget and models discovery** (D141): `[limits] budget_usd` (USD per
  `budget_period` = UTC `day`/`month` or `total`; 0 = unlimited) rejects billable data-plane
  requests with 429 `budget_exceeded` once recorded spend reaches the cap, before any
  upstream call (the rejection is recorded with 0 attempts), and MCP catalog `tools/call`
  entries enforce the same cap as a `budget_exceeded` tool error (D215); admin records
  and `/metrics` expose remaining budget. `GET /v1/models?include=pricing,aliases` adds effective
  input/output prices per million tokens (cheapest target) and aliases per canonical model;
  default `/v1/models` shape is unchanged.

## 7. Routing, models, tools

- **Full catalogs** (D290–D294): aggregators expose the provider's complete catalog — one
  `Model` row per upstream model per standardized surface and one `Entry` per media model or
  tool, each with its own `input_schema` and price. `compute_cost` treats a `usd` rule plus a
  `usd` measure as authoritative (skips other rules, no `calls`+`usd` double count);
  `sort_price` for Tool/Media falls back to a `usd` rule when no `calls` rule exists.
- **Bare model names** (D14): `catalog` maps a canonical name to every plugin that serves
  it. **Aliases** (D18, D72, D187) are a single-step rename applied before the lookup; an
  alias may shadow a model name — the shadowed model's rows are renamed to the target in
  the same transaction on every alias set/remove, so provider rows from both names join one
  price-sorted chain (no refresh needed); `aliases_set` requires an existing canonical
  target that is not another alias, and dangling aliases resolve to `unknown_model` 404
  (D105).
- **Fallback chain** (D18, D22, D62, D86, D91): `routing.plan(surface, model_name)` sorts
  targets by `sort_price` — the cost of the surface's canonical call, computed by the one
  pure `shared::price::sort_price` function (`catalog` on catalog writes, `control` on
  operator edits); operator price edits change it. Ties break by plugin id, then declared
  name. No reliability re-ordering in v1 (D78).
- **Failover** (D22, D56, D188, D248): the chain is ordered once per round; `ingress` walks
  it, failing over at once on any error or timeout **before the content commit** (first
  real content/state frame queued; headers may already be sent — the wire commit),
  including a provider stream whose first event is `finish` `reason=error`; a keepalive
  moves neither commit. No retries; after headers a pre-content failure is an in-protocol
  SSE error frame on HTTP 200 (never followed by `[DONE]`), and after the content commit
  errors are in-protocol (D67).
- **Prices** (D53, D62, D147): rate rules over usage measures (`input_tokens`, `output_tokens`,
  `cached_input_tokens`, custom `measures`), written from the descriptor, editable by the
  operator (`price_source = 'operator'` survives refresh), reset to the plugin default on
  demand; `telemetry` computes the cost. An empty rule list means price unknown (cost 0
  unless `measures.usd`, sorts last). `GET /v1/models?include=pricing` publishes
  effective per-million-token prices of the cheapest target (D141); aliases are routing
  metadata, listed only with `?include=aliases` or in the admin API.
- **Tool resolution is always on** for chat (D35, D61, D88, D90, D140, D147): `ingress`
  merges catalog entries into the chat request's `tools` according to `[tools] merge`
  (`matching` default = keywords in request text; `all` = every entry whose `mcp_name` is
  not already client-declared; `off` = none), capped at `[tools] merge_max = 32` entries
  after filtering in `mcp_name` order (0 = uncapped); every tool call in a round that resolves to
  the catalog (and is not shadowed by a client-declared tool) is run by the router via
  `invoke(surface = entry.kind, entry = manifest.name, payload = full opaque envelope, D90)`
  and fed back, at most 5 rounds; if any call is left for the client the whole round's tool
  calls are forwarded and the loop ends; a failed tool run becomes an error result fed to
  the model.
- **Realtime** (D83, D100): `provider_host` measures committed session seconds
  (`usage {"measures":{"seconds":N}}`); the realtime handler sums `response.done` usage
  into the token columns under the D85 convention
  (`tokens_in = input_tokens − input_token_details.cached_tokens`, clamp 0;
  `cached_tokens_in = cached_tokens`; `tokens_out = output_tokens`). One `requests` row
  per session and one `request_attempts` row per attempted target (the winning attempt
  carries committed duration and usage); `first_event_ms` for an open starts at the
  invoke call and includes pool-queue wait. The realtime request payload has no `session`
  object in v1 — the client configures the session via `session.update`.
- **Transparency** (D16, D60, D88, D103, D129): the router reads only `model` and what translation
  needs; unknown top-level client fields are kept in `extensions` and re-emitted on the
  response to that request (nested unknowns are dropped); the provider's answer is
  returned translated to the client's wire format. Model-specific reasoning controls
  (`reasoning_effort` on OpenAI Chat, `reasoning` on Responses, `thinking` on Anthropic
  Messages) are not normalized fields — they travel in `extensions` (D118). The request
  additions are merging catalog entries into chat `tools` (D88) and the configured
  system-prompt injection (D129).

## 8. Flows (L3)

| Flow | File |
| --- | --- |
| LLM chat request (with attempt loop and tool resolution) | [`llm-chat-request.md`](../spec/L3-flows/llm-chat-request.md) |
| Router-side tool resolution | [`tool-resolution.md`](../spec/L3-flows/tool-resolution.md) |
| Standardized surfaces: decisions, audio, embeddings | [`standardized-surfaces.md`](../spec/L3-flows/standardized-surfaces.md) |
| Images endpoint (`/v1/images/generations` → media entry) | [`media-images.md`](../spec/L3-flows/media-images.md) |
| Realtime session | [`realtime-session.md`](../spec/L3-flows/realtime-session.md) |
| Provider load, install, refresh | [`provider-load.md`](../spec/L3-flows/provider-load.md) |
| Catalog discovery (models) | [`catalog-discovery.md`](../spec/L3-flows/catalog-discovery.md) |
| MCP tool call (search → call → opaque invoke) | [`mcp-tool-call.md`](../spec/L3-flows/mcp-tool-call.md) |
| MCP admin tools / admin REST | [`mcp-admin.md`](../spec/L3-flows/mcp-admin.md) |
| Admin UI (embedded SPA on the admin listener) | [`admin-ui.md`](../spec/L3-flows/admin-ui.md) |
| Skills over MCP | [`mcp-skills.md`](../spec/L3-flows/mcp-skills.md) |

> v0.4.0 adds no new flow files: the update flow (D247) and the analytics query (D251) are
> covered by `provider-load.md` / `mcp-admin.md` / `admin-ui.md`, and streaming keepalive
> with the wire/content commit points (D248) is folded into `llm-chat-request.md`
> (best-effort, D51). v0.5.0 adds registry install/update (D261, D263, D265, D266), OAuth
> (D270–D272) and lazy boot / caches (D267–D269): provider-load follows the source
> grammar and registry resolution, `mcp-admin.md` covers ops 26–40, and the registry/OAuth
> flows are folded into `provider-load.md` and `admin-ui.md` (best-effort, D51).

## 9. State and configuration

- **One SQLite database holds everything** (D20, D24, D55): plugins (incl. `dependencies`,
  `catalog_ttl_s`, `synced_at`, `sync_error` since migration 0004, D147/D148), settings,
  models, entries, skills, aliases, requests, request_attempts, the FTS index, and the
  two hourly analytics rollups `analytics_requests_hourly` / `analytics_attempts_hourly`
  plus the raw covering indexes (migration 0005, D251), and the nullable `timeout_ms` column
  on `models`/`entries` (migration 0006, D248), `registries` + `plugins.registry_id`
  (0007, D261), `plugin_updates`/`plugin_update_meta`/`plugin_source_tags` (0008, D265),
  `oauth_grants`/`oauth_flows`/`oauth_configs` (0009, D271) and `plugins.descriptor_hash`/
  `descriptor_json` + `plugins_due_sync` (0010, D268; `user_version = 10`); analytics reads
  use a dedicated read-only WAL connection. Plugin catalog snapshots live in
  `plugins/<slug>/data/` files, not SQLite; the update state lives in
  `updates/state.json` (D247); the Wasmtime precompiled cache lives under
  `<managed_dir>/cache/wasmtime` (D267); the planned usage
  telemetry state `telemetry.json` is not in v0.5.0 (D255). DDL:
  [`spec/data-shapes.md`](../spec/data-shapes.md) §1. Only `store` touches it (D55).
- **Settings are dynamic** (D24, D73): a module declares the values it needs; the operator
  sets them in the database (`admin_settings_set`); a change hot-swaps without a restart.
  An invocation sees the settings snapshot taken at its start; new invocations see the new
  value. The snapshot comes from `shared::settings::SettingsSource`, implemented by `store` and
  injected at the composition root (D102). The boot settings file is the only configuration
  file (D24, D71).
- **Boot settings** (D33, D45, D71): TOML at `~/.atomic-router/config.toml`, `--config
  <path>` override, read once at start: listen addresses, database path, managed directory,
  default plugins, `[registries]` (`default`, `sync_interval_s`, D261), `[oauth]` (D271),
  timeouts (incl. `sync_ms`, D147, and `registry_sync_ms`, D261), limits (incl. spend budget
  `[limits] budget_usd`/`budget_period`, D141, `catalog_check_interval_s`, D147, and the
  runtime-scale keys `wasm_bytes_cache_mib`, `component_cache_max`,
  `component_cache_bytes_mib`, `precompiled_cache`, `precompiled_cache_mib`,
  `descriptor_sweep_interval_s`, `catalog_sync_concurrency`, `wasm_pooling`, D267–D269; new
  budgets for full catalogs: `describe_ms` 30 s, `sync_ms` 45 min, `cpu_budget_ms` 120 s,
  `memory_mib` 512, descriptor cap 64 MiB, D297),
  catalog tool merge (`[tools] merge` default `matching`, `merge_max`, D147), telemetry
  retention (`[telemetry] retention_days` / `analytics_retention_days`, D251; the usage
  telemetry keys are planned, D255), self-update (`[update]`, D247; incl.
  `plugin_check_interval_s`, D265), refresh interval,
  system-prompt injection (`[system_prompt]`, D129),
  MCP Host allowlist and reveal gate (`[mcp]`, D135), opt-in data-plane tokens, rate
  limit and CORS (`[auth]`, `[limits] rate_limit_rpm`, `[cors]`, D136); default contents
  in `config/default.toml`; unknown keys fail boot (D82). Managed directory layout and
  bootstrap order in [`spec/data-shapes.md`](../spec/data-shapes.md) §2.
- **Request records** (D25, D68, D140, D141, D143, D148): `requests` +
  `request_attempts` (nested `call-plugin` calls add attempt rows on the same request with
  the dependency's plugin id and cost); ids are UUIDv7 (also `X-Request-Id`); no prompt or response content — media invocations store
  only their output URLs/metadata (`media_output`) for the record detail preview; 30-day
  retention by default. Chat records carry the estimated `prompt_breakdown` (router
  instruction / merged tools / client); `/v1/images/generations` records kind `image`,
  wire format `openai_images`; budget rejections are 0-attempt 429 `budget_exceeded` error rows; admin records
  list adds filter-wide counts by model/alias/plugin, budget status and CSV export
  (`format=csv` or `Accept: text/csv`); the analytics op aggregates them (and the hourly
  rollups) into tokens/cost/latency/error views (D251, §10). A plugin instance is keyed by source id: a second
  install of the same key replaces its named settings (a new `api_key` replaces the old);
  two keys need two distinct local wasm names (two plugin instances in the fallback chain).

## 10. Administration

- **Admin API**: REST under `/api/v1/admin` — resources **plugins, settings, aliases,
  models, tools, records** (D34, D63); `Authorization: Bearer <token>` from
  `<managed_dir>/admin.token` (D69, minimum 32 chars, constant-time compare, live rotation
  via `atomic-router rotate-admin-token`, re-read per request and fail-closed on a
  missing/unreadable/malformed file — D222) is required on REST only — the `admin_*` MCP
  tools ride the MCP plane (any-key by default or `[mcp] require_token = true`, D79,
  D211); `admin_connect_info` adds `mcp_requires_token` (D211). The admin listener also serves unauthenticated
  `GET /healthz`, `/readyz`, `/metrics` (Prometheus text, aggregate counters, D136), as
  does every listener for `/healthz`/`/readyz`. Every admin op logs one INFO `admin op`
  line (REST and MCP, D136). The CLI is process management plus `auth <plugin>` (`--flow`, `--no-browser`,
  `--complete <url>`, `--status`, `--disconnect`, `--timeout`) — `rotate-admin-token`,
  `service install|uninstall|status|start|stop|restart`, `connect`, and the
  `--data-addr`/`--mcp-addr`/`--admin-addr` listener overrides (D19, D136, D180, D182,
  D192) — all admin operations stay on REST/MCP; the same listener serves the embedded
  admin UI SPA (D131, D132). Admin REST
  POST/PUT require `Content-Type: application/json` (415 `unsupported_media_type`) and bodies
  are capped at `body_limit_bytes` (413 `payload_too_large`), like the data plane (D115).
- **Parity by construction** (D37, D63, D93): the 40 operations are annotated Rust
  functions; one macro generates the REST route and the `admin_*` MCP tool. Shapes, path
  keys, list wrapper and error details: [`spec/data-shapes.md`](../spec/data-shapes.md) §6.
  `Plugin` carries `dependencies`, `missing_dependencies`, `catalog_ttl_s`, `synced_at`,
  `sync_error`, `missing_settings`, `models_count` and `entries_count`;
  `admin_plugins_install` resolves dependencies; `admin_plugins_remove` is 409
  `details.dependents` unless `force=true` (D147, D148, D184). `admin_connect_info`
  (`GET /api/v1/admin/connect`, D190), returns the bound URLs, client key rule (data plane and MCP plane stated separately, D231),
  counts and client snippets (never secret values). Ops 21–24 are the update surface
  (`admin_update_info|check|apply|ignore`, `GET /update`, `POST /update/check`,
  `POST /update/apply` → 202, `POST /update/ignore`; D247) and op 25 the analytics
  query (`admin_analytics_query`, `GET /analytics`, `?format=csv`; D251). Ops 26–29 are
  plugin updates (`admin_plugins_updates`, `_updates_check`, `_update`, `_update_all`,
  D266), 30–35 the registries (`admin_registries_list|get|add|remove|sync|plugins`, D261)
  and 36–40 the OAuth surface (`admin_plugin_oauth_start|status|complete|disconnect|cancel`,
  D272, D336). The three telemetry ops are planned, not in v0.5.0 (D255). Shapes:
  [`spec/data-shapes.md`](../spec/data-shapes.md) §6.
- **Admin UI** (D131, D132): the admin listener also serves an embedded SolidJS + Tailwind
  v4 SPA, styled as a sibling of aimlapi.com, built from `ui/` (`npm run build` →
  committed `ui/dist`) and packed into the binary with `include_dir!` by
  `crates/admin-ui`, rebuilt on the aimlapi UI kit (`ui/src/uikit/`, D252; new IA and
  root-portaled popovers D275–D277). Sidebar: Overview · SET UP (Connect, Plugins, Models,
  Tools & media, Aliases) · OBSERVE (Records, Analytics) · ROUTER (Settings, Docs ↗).
  Settings is instance-only (update card exposing the router update and the plugin-updates
  line, read-only access & auth, docs links); plugin settings live on
  `/plugins/:id?tab=settings` (incl. the OAuth connect/disconnect control). Connect has
  one tab per client (`?client=` deep links: Claude Code, Codex, Cursor, OpenCode, Hermes,
  Pi, Freehand, OpenAI SDK, MCP client). Plugins adds the Discover registry browser
  (install / update / reinstall / replace, Add repository, Sync now), update badges,
  Update all / Check for updates. It covers all 40 operations plus the **Analytics** page
  and the update banner: login, overview, connect (URLs, client key rule, client
  snippets, `admin_connect_info`), plugins, models (operator prices), tools & media (FTS
  search with prices, prices), aliases, records (alias/plugin/model filters, counts,
  budget, CSV export; detail shows attempts, media output previews/links and the
  estimated prompt breakdown); every popover portals to `document.body` (layer scale
  tooltip 9000 < dialog 10000 < popover/select 10100 < toast 11000); docs links come from
  one `ui/src/lib/docs.ts` map guarded by `docs.test.ts` (D277). `GET /` and client routes return `index.html` (`no-cache`),
  `/assets/*` return hashed files (`immutable`), any other committed `ui/dist` file (e.g.
  `/fonts/*`, the Inter OFL notice) is served by its relative path before the `index.html`
  fallback, static files need no auth; the SPA calls the same REST API same-origin with
  `Authorization: Bearer <token>` from `<managed_dir>/admin.token`, stored in
  `localStorage`, and a 401 returns to login.
- **Three listeners** (D46, D71): data plane, MCP plane, admin API, each on its own port.

## 11. Failure, observability, security

- **Failure** (D56, D59, D67, D81, D188, D248): fail over before the content commit on any
  error, timeout, trap or missing setting (including an in-band provider stream `finish`
  `reason=error` before any client event; its attempt row has `http_status` NULL); no
  retries. **Chain exhausted before headers (last-failure-wins)**: the client receives the
  last attempt's failure in its own kind — provider error → `provider_error` (provider
  status; 502 for an in-band pre-content stream error), deadline → `timeout` 504,
  trap/`cpu_budget`/memory → `wasm_trap` 502, missing setting → `configuration_error` 400,
  session limit → `overloaded` 503, module protocol failure → `chain_exhausted` 502 (only
  when no more specific kind applies); `total_ms` expiry before headers is `timeout` 504
  (`details.deadline: "total_ms"` on `RouterError`). After the wire commit (headers sent)
  a pre-content failure is an in-protocol SSE error frame on HTTP 200, never followed by
  `[DONE]`; after the content commit a failure is an in-protocol error event (code
  `timeout` for `idle_ms` / `total_ms`; `idle_ms` runs only after the content commit). Deadlines, timeouts and cancellation in D59/D82; error envelopes
  per listener in [`spec/data-shapes.md`](../spec/data-shapes.md) §4. The data-plane
  envelopes (OpenAI, Anthropic, Decisions) carry `code`/`type` and `message` only;
  `RouterError.details` is serialized in the admin REST envelope and MCP tool-error text
  (D114). A realtime WS upgrade refusal surfaces the upstream status text and bounded
  response body (`ws-connect` error string), and the module's `provider_error` keeps an
  upstream JSON error envelope's status/code/message (D123).
- **Observability** (D68, D251): one request record per client operation that reaches a
  provider or runs a catalog tool, with attempt rows; read via `admin_records_list` /
  `admin_records_get`, and aggregated by `admin_analytics_query` over the hourly rollups
  (tokens, cost, latency, errors by model/provider/tool/kind/time).
- **Security** (D69, D79, D135, D136): [threat model and posture](../spec/security.md);
  plugins sandboxed (D31, D57); loopback by default (non-loopback binds log a WARN); data
  and MCP (including admin tools) accept any key (D15) unless `[auth] data_tokens` is set
  (data plane) and/or `[mcp] require_token = true` (MCP plane, same tokens, D211); a LAN
  MCP bind exposes all 40 admin tools without it; only REST admin requires the bearer
  token; secret settings masked (`reveal` over MCP needs the admin bearer or `[mcp]
  reveal_secrets = true`); managed tree private (0700 dirs / 0600 files incl. logs and
  plugin `/data`, D199); backups are `router.sqlite3` (`.backup`), `admin.token`,
  `config.toml` and `plugins/` (D198, self-healing missing modules from the recorded
  source); plugins unsigned but sha256-recorded; the self-updater verifies a minisign
  Ed25519 signature over `SHA256SUMS` (trusted comment `atomic-router <tag>`) before
  replacing the binary and fails closed (D247); anonymous telemetry is design-only in
  v0.5.0 (nothing is sent; D255) and its planned design is an allowlisted ≤ 2 KiB
  snapshot, never prompts/keys/model names, opt-out (`DO_NOT_TRACK`, D250).

## 12. Risks and limits

| Risk / limit | What it means | Mitigation or acceptance |
| --- | --- | --- |
| **Switchyard is 0.x** | Fast-moving API, low download count | Pin `=0.5.0`, import only in `translation`, normalized JSON owned by the router (D75) |
| **Wasmtime / component-model churn** | 52.0.0 is current; WIT and WASI 0.3 async APIs can move | Pin exact; `provider-sdk` isolates guest authors; contract versioned exactly `0.4.0` (D57, D84, D147, D257, D270) |
| **Unsigned third-party plugins** | A plugin can be malicious; a combo can call its dependencies | Sandbox, allowlist, budgets, settings scoped to the plugin; `call-plugin` limited to declared dependencies, validated entries/models, depth 8; sha256 recorded (direct GitHub installs) or verified against the registry index (`sha256`/`size_bytes`), no minisign on indexes in v1 — trust the GitHub tag/owner (D69, D148, D261, D263, spec/security.md) |
| **Any-key loopback** | Any local process or web page can spend via data/MCP | Accepted (D15); the admin token gates the REST admin listener only, the MCP admin tools are any-key by default (D79); loopback bind by default, `Host` allowlist on MCP (D135), opt-in `[auth] data_tokens`, `[mcp] require_token` (D211), rate limit/CORS on data and MCP planes (D136, D226) |
| **Local single-user scale** | One developer's machine: hundreds to thousands of plugins, up to 8192 entries per plugin (monid ~5,300), one SQLite file | FTS5 index in SQLite, instance pool 64 (16 GiB ceiling), `max_realtime_sessions` 16, global FIFO queue bounded by `total_ms` (realtime open: `first_event_ms`); dynamic catalogs are snapshotted in `/data` and synced on a TTL; bounded count+byte LRU caches for wasm bytes and compiled components (`Arc<Compiled>`, eviction-safe), single-flight off-thread `compile_async`, Wasmtime on-disk precompiled cache under `<managed_dir>/cache/wasmtime`, lazy boot from persisted descriptor snapshots (`descriptor_json`/`descriptor_hash`), due-time catalog sync (`plugins_due_sync` index + `catalog_sync_concurrency` semaphore, per-plugin locks), generation-keyed alias/chain/public-model caches, borrowed `EntryMeta` in chat tool merge, and per-plugin counts SQL (D267–D269); `[tools] merge` defaults to `matching` (stopword-filtered whole words) + `merge_max = 32` so large catalogs do not flood prompts; `tools/list` paginates at 100, `search_tool` ranks priced entries first then name/tag-weighted bm25 (D70, D82, D100, D147, D204, D205, D242) |
| **Streaming commit points** | A failure after the content commit cannot fail over; headers sent make a pre-content failure an SSE error frame on HTTP 200 | Keepalives are not content (failover stays open); after the content commit streams receive an in-protocol error event (D56, D67, D248); accepted |
| **Tool loop latency & cost** | Up to 5 model rounds + tool runs per request; catalog tools merge into every chat prompt (matching + 32 cap by default since D205; measured ~5,441 prompt tokens with 10 entries under D140's uncapped `all`) | `tool_rounds = 5`, `total_ms = 0` (unlimited since D248; `idle_ms` / `nonstream_ms` bound each attempt), every round recorded as an attempt (D59, D61, D68); `[tools] merge` (`matching` default, `merge_max`) bounds the merge and `X-Atomic-Router-Merged-Tools` reports the count (D140, D147, D205); record `prompt_breakdown` attributes it |
| **Transparency limits** | Cross-format translation keeps only normalized fields; nested unknowns are dropped | Unknown top-level fields are preserved in `extensions` and re-emitted on the response to that request (D60, D88, D103); accepted |
| **Realtime is OpenAI-Realtime-shaped** | Modules must know OpenAI Realtime events | Module-side adaptation (D44, D58); accepted |
| **First-run network** | Default plugins and GitHub installs need the network; boot continues on failure | Boot warns and skips; retry next boot or `admin_plugins_install` (D77) |
| **Storage growth** | Records grow with every request | 30-day retention by default, prune at boot and daily (D68) |
| **Deferred features** | Caching/dedup, per-token/per-key budgets (global `[limits] budget_usd` is in, D141), provider pinning, reliability re-ordering, CLI tool runs, semantic search + local embedding model, standardized models as MCP tools, Bedrock Converse route, async run handles, other git hosts and rollback commands | Listed in D78 with the ADR that reopens each; D136 adds the opt-in data-plane tokens/rate limit/CORS and self-hosting ops |

## 13. Alternatives considered

| Question | Chosen | Rejected alternatives and why |
| --- | --- | --- |
| Wasm host (D3, research 2026-12-21) | Wasmtime 52 + component model + WIT | Extism (weaker typed boundary, extra layer); Wasmer / WASI P1 (weaker fit with the component-model direction) |
| Provider boundary (D13, D26, D57) | One generic `invoke` with JSON envelopes; realtime exception (D58) | Per-surface WIT interfaces (a new interface per surface, no generic tools/media); raw wire bytes over the boundary (every module would parse every client format) |
| API-format library (D2, D75) | `switchyard-protocol` + `-translation` inside `translation` | Writing stream translators ourselves (the hardest commodity part); `switchyard-server` (we own listeners); `switchyard-libsy` (unused once routing is our policy) |
| Routing policy (D17, D22, D56, D78) | Bare names, price-sorted chain, failover before commit, no judged routing, no reliability re-ranking in v1 | Judged routing with decision models (spend and policy before the request); retries within a provider (latency); provider pinning syntax (alias/price edits suffice in v1) |
| Realtime (D42, D44, D58) | One client-facing OpenAI Realtime protocol, adaptation inside the module | Per-family native paths (D38, three SDK paths); a router-side translator per family (router learns provider wire formats) |
| Configuration (D20, D24, D33, D71) | One SQLite store + one small TOML boot file | Flags/env only (too many knobs); a full YAML/TOML config with reload (two sources of truth); config files for settings (no hot-swap) |
| Admin surface (D19, D37, D63) | REST under `/api/v1/admin` + MCP admin tools generated by one macro | CLI (another surface to build); REST only (agents could not edit the router); MCP only (scripts cannot curl) |
| Tool search (D28, D70) | SQLite FTS5 `search_tool` in v1; semantic later | Vamana graph + embeddings + a local model download in v1 (runtime and first-run cost for no v1 consumer) |
| Tool naming (D39, D64) | Composite `org_repo__asset__tool`, hash-truncated at 64 chars | Central registry (no one hands out namespaces); flat plugin-local names (collisions) |
| Pricing (D53, D62) | Rate rules over usage measures in the router's schema; operator edits win | Plugin-created SQL tables (two schemas, two writers); fixed token-only schema (media cannot express seconds/images) |
| Embedding model (D36, D50, D70) | Provider-module embedding models; no local model in v1 | Bundled model in the binary (size, contradicts "no models of its own"); local download in v1 (deferred with semantic search) |
| Standardized models over MCP (D27, D74) | Standardized APIs only in v1 | JSON ↔ normalized mapping per model with no named consumer (a second contract) |
| Opaque calls (D21, D66) | Synchronous single-in/out in v1 | Async run handle with poll/stop/feedback (no v1 consumer; module can poll inside) |
| Listeners (D46) | Three separate loopback listeners | One listener with path prefixes (streaming traffic could block operator calls; three fixed loopback ports are cheap) |

## 14. Tech stack

Exact pins from crates.io on 2026-12-23 (D75, D106; research
[spec-closeout-references](./research/2026-12-23-spec-closeout-references.md) and
[spec-closeout-additions](./research/2026-12-23-spec-closeout-additions.md)). Status words:
**decided** (an ADR) · **tentative** (chosen, not contentious) · **open** (a ledger row).

| Piece | Choice | Status |
| --- | --- | --- |
| Language | Rust, edition 2024 (toolchain `1.100.1` pinned in `rust-toolchain.toml` with `rustfmt` and `clippy` components) | decided (D1, D75, D94, D106, D107) |
| Async runtime | `tokio` 1.55.0 | decided (D75) |
| HTTP server | `axum` 0.8.9 (`ws`, `multipart` features), `tokio-tungstenite` 0.30.0 | decided (D75, D106) |
| HTTP client | `reqwest` 0.13.5 (rustls) | decided (D75) |
| MCP server | `rmcp` 3.17.0 — MCP revision 2026-07-28, stateless Streamable HTTP | decided (D32, D75) |
| Database | SQLite via `rusqlite` 0.44.0 (`bundled`), WAL | decided (D24, D75) |
| Wasm host | `wasmtime` 52.0.0 + `wasmtime-wasi` 52.0.0 (WASI 0.3 async; clocks/random/filesystem imports, D85) | decided (D3, D75) |
| Wasm tooling | `wit-bindgen` 0.64.1; guest builds with `cargo build --release --target wasm32-wasip2` (rustc's `wasm-component-ld`); `cargo-component` 0.21.1 pinned but cannot decode `wit-bindgen` 0.64.1's world | decided (D3, D75, D112) |
| API formats | `switchyard-protocol` 0.5.0, `switchyard-translation` 0.5.0 (no `-libsy`) | decided (D2, D75) |
| Serialization | `serde` 1.0.230, `serde_json` 1.0.157 | decided (D75) |
| IDs / hashing / RNG | `uuid` 1.29.3 (v7), `sha2` 0.11.3, `base64` 0.23.1, `getrandom` 0.4.4 (admin token) | decided (D75, D106) |
| Errors / logs / args / schemas | `thiserror` 2.0.21, `anyhow` 1.0.105, `tracing` 0.1.45, `tracing-subscriber` 0.3.24, `clap` 4.6.10 (`--config`, listener overrides and `service`/`connect`/`rotate-admin-token`/`auth` subcommands), `schemars` 1.2.3 | decided (D75, D106, D180, D182, D192) |
| Dev dependencies | `tempfile` 3.27.0 (temp managed dirs); `reqwest`, `tokio-tungstenite` as test clients | decided (D94, D106) |
| Tool search | SQLite FTS5 (`bm25`), in-database | decided (D70, D104) |
| Realtime | OpenAI Realtime face, module-side adaptation | decided (D42, D44, D58) |
| Admin UI | SolidJS 1.9.21, `@solidjs/router` 0.16.3, Vite 8.4.4, TypeScript 7.1.2, Tailwind CSS 4.3.5, class-variance-authority 0.7.1, clsx 2.1.1, tailwind-merge 3.7.3, aimlapi kit deps `@kobalte/core` 0.13.15, `@floating-ui/dom` 1.7.4, `tailwind-variants` 3.1.1, `unplugin-icons` 24.0.1, `@iconify-json/ph` 1.2.2, `@iconify-json/lucide` 1.2.169, dev tooling `dependency-cruiser` 17.4.3, `knip` 6.58.0, `jscpd` 5.4.4; `ui/dist` committed, embedded with `include_dir` 0.7.4; design tokens and UI-kit recipes ported from aimlapi-front | decided (D131, D132, D144, D237, D252, D254) |

Version policy: exact `=x.y.z` pins in the workspace `Cargo.toml` and `Cargo.lock`; bump
deliberately.

## 15. Implementation

Exact file manifest, crate-dependency allowlist, per-phase write allowlist (P0–P6), test
doubles, named test cases, fixture format and verification order:
[`spec/implementation-plan.md`](../spec/implementation-plan.md) (D78, D94, D97, D98, D107, D109). P0–P6 are
implemented (plus the drift-1 fix, D111–D116; Phase C1 aimlapi module, D117; Phase C3
fixes, D118–D120; Phase D2 aimlapi all surfaces, D121; Phase D4 findings fix, D122–D123; Phase D7 realtime relay fix, D124; OpenRouter provider module, D125; fal.ai provider module, D126; Monid tool provider module, D127; Jobs API plugin, D128; system-prompt injection, D129; Hirebase plugin + `jobs` skill, D130; embedded SolidJS admin UI, D131–D132); tool merge modes + prompt breakdown, D140; budget, `/v1/models` pricing/aliases, record counts/CSV, D141–D142; wire validation, media prices/search, `/v1/images/generations`, media output, D143; Dependabot policy, D144);
`AGENTS.md` carries the commands that run. Contract 0.2.0 (0.3.0 since D257, 0.4.0 since D270) dynamic catalogs, dependencies, atomic-mail/jev/jobs and distribution, D147–D178; release matrix, D179; installer progress, busy-port fallback, listener overrides, `--help` and service mode, D180–D183; sync after a key is set and admin UI sync states, D184–D186; alias chain merge, pre-commit stream-error failover and the Aliases page help, D187–D189; connect info, Connect page and `atomic-router connect`, D190–D192; README slimming, user-docs consolidation and the bundled-skills budget, D193; v0.2.0 release prep, D194; docs/spec truth alignment for D180–D192, D195; bound-port discovery, service robustness, backup self-heal and file permissions, D196–D199; v0.2.0 tryout API/alias/error/merge/search fixes, D200–D205; jobs/atomic-mail/records fixes, D206–D208; admin UI Connect/clarity, D209–D210; `[mcp] require_token` + `mcp_requires_token`, docs/spec/skills truth pass (48 KiB skills cap) and v0.2.1 prep, D211–D213; housekeeping skill, D214; EGM review 6 cleanup — connect key-guidance/override/sample-model fixes, per-config systemd unit, CI/release hardening, UI a11y and helper tests, 64 KiB skills cap, docs truth pass, D231–D240; test-only seams + graceful teardown/coverage script, D241; v0.3.0 prep + acceptance lows (`service status`/`install` invalid-config best-effort, `plugins_refresh` short refs, `search_tool` relevance), D242; verification-gate drift repair, CI coverage job and D215–D241 docs truth pass, D243; v0.3.0 verification gate, D244; v0.3.1 release fixes (zero-price MCP tools bypass the spend budget, plugin remove short refs, version/default ids), D245; v0.4.0 wave — auto-update, D247; streaming keepalive/timeouts + contract 0.3.0, D248, D257; aimlapi-only default plugins, D249; telemetry design, D250, D255; usage analytics rollups + query op, D251; admin UI on the aimlapi UI kit, D252; public presentation, D253; anti-slop gates, D254; v0.4.0 integration, D256; review-wave fixes + docs/coherence sweep, D257; v0.4.0 release and final coherence pass, D258; v0.5.0 wave, D260–D281; v0.6.0 design — full provider catalogs (models, per-model media/tool entries, snapshot v2, schema compaction, pricing/`usd` semantics, invocation flows), host limits/paging/storage fixes, OAuth correctness + UI flicker fix, `atomic-mail` removal, versions v0.6.0 / v0.2.0, D290–D309.

## 16. Open questions

The ledger in [`spec/open-questions.md`](../spec/open-questions.md) closed on
2026-12-23 for Q1–Q87; **Q88–Q91 are open v0.5 follow-ups** (3D route, minisign
signing, OAuth step-up, default plugin set). New gaps are added there as new numbered rows. v0.5.0 — plugin registries and the plugins repo, source grammar, actionable errors, plugin updates, host-managed OAuth + contract 0.4.0, 3D `mesh_generate` media entry, runtime scale (LRU caches, precompiled cache, lazy boot, due-time sync), e2e smoke in CI, admin UI IA/Connect tabs/popovers/docs links, design assets, D260–D279, review notes D280 and integration D281.
