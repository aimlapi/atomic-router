---
name: atomic-router
description: Use the local atomic-router for LLM chat, realtime, decisions, audio, embeddings and MCP tools; install and start it as a service, connect a client, set provider keys, find models and tools, call the admin API, and discover router skills.
---

# atomic-router

A local router on `127.0.0.1` with three listeners (defaults): data plane `:8787`, MCP
Streamable HTTP `:8788/mcp`, admin REST `:8789/api/v1/admin` + admin UI `:8789/`
(v0.5.0, provider contract `atomic-router:provider@0.4.0`; 39 admin ops). The
data and MCP planes accept any client key or none unless `[auth] data_tokens` is set
(then a data-plane request must send `Authorization: Bearer <token>` or
`x-api-key: <token>` matching one configured token; paste `atomic-router-local`
otherwise; required mode shows the placeholder `<your data_token>`). `[mcp]
require_token = true` (needs non-empty `[auth] data_tokens`) also requires one of those
tokens on every `/mcp` request, `initialize` included (401 `unauthorized` otherwise). The
admin REST plane needs `Authorization: Bearer <token>` from `<managed_dir>/admin.token`
(default `~/.atomic-router/admin.token`).

## Install, service, ports

```sh
curl -fsSL https://raw.githubusercontent.com/aimlapi/atomic-router/main/install.sh | sh
```

The same script is a release asset at
`https://github.com/aimlapi/atomic-router/releases/latest/download/install.sh` — like
any `curl | sh`, pin `ATOMIC_ROUTER_VERSION` or read it first. It detects Linux x86_64 or
macOS (x86_64/arm64), downloads the binary and `SHA256SUMS`, verifies the checksum,
installs to `$HOME/.local/bin` (step lines, download progress bar on a terminal), then
runs `atomic-router service install` by default so the router starts now and on every
login (`ATOMIC_ROUTER_NO_SERVICE=1` skips that step; a failed service install or a
service that never answers exits 1). Env vars: `ATOMIC_ROUTER_VERSION`,
`ATOMIC_ROUTER_INSTALL_DIR`, `ATOMIC_ROUTER_GITHUB_TOKEN` (private forks; sent only to
the GitHub base origin). First boot writes
`~/.atomic-router/{config.toml,admin.token,router.sqlite3}` and installs the aimlapi
provider plugin (the only default plugin, D249) and boot-seeds the default plugin
registry `github:aimlapi/atomic-router-plugins` (8 more providers, contract 0.4.0,
installed on demand with `registry:<id>`).

- **Service (D197):** `atomic-router service install|status|start|stop|restart|uninstall`
  (macOS LaunchAgent, Linux systemd user unit; `--config` is respected; `uninstall` stops,
  removes the unit and keeps config and data). The launchd label
  (`com.aimlapi.atomic-router.<8 hex sha256>`) and the systemd unit name
  (`atomic-router-<8 hex sha256>.service`, D234) are unique per canonical config path so
  parallel installs/HOMEs coexist; the unit carries install-time `HOME`/`PATH` and
  `Umask 0077`; install is idempotent (bootout/poll/bootstrap/kickstart retries, failure
  restores the previous unit), migrates a legacy fixed label/unit, and start/stop/restart
  are idempotent. `status` reports `running` only from a live `run.json` + `/healthz`
  probe, prints live addresses, warns on a foreign loaded job/unit and reports a
  crash-looping service as `running: no` with log tail. With a syntactically invalid
  config, `service status`/`install` warn and fall back to `$HOME/.atomic-router` instead
  of exiting 1 (D242). Logs are
  `~/.atomic-router/logs/` (0700 dir, 0600 files). `atomic-router --help` documents
  config discovery, listeners, flags and the service commands.
- **Ports and `run.json` (D196):** `[listen]` defaults `127.0.0.1:8787/8788/8789`; port
  `0` is OS-assigned. If a configured address cannot be bound the router logs a WARN and
  binds the same host on an OS-assigned port instead; boot fails only if that also fails.
  Boot writes the actual bound addresses to `<managed_dir>/run.json` (0600, removed on
  clean shutdown); the readiness line on stderr is
  `listening data=<addr> mcp=<addr> admin=<addr>`. `connect`, `service status` and every
  self-reference (prompt MCP URL, MCP Host allowlist) follow the bound addresses; on a
  wildcard LAN bind set `[system_prompt] mcp_url` to the URL agents use. Per-run
  overrides: `--data-addr host:port`, `--mcp-addr`, `--admin-addr` (validated like
  `[listen]`, not written to config or the service unit).

## Connect a client

- Admin UI → **Connect** (`http://127.0.0.1:8789/connect`), the CLI
  `atomic-router connect` (reads `run.json`; live → fetches `GET /api/v1/admin/connect` from
  the bound admin address, else probes `--admin-addr` first (D232), then configured
  addresses with a note naming `run.json`, the readiness line and the Connect page) or
  `GET /api/v1/admin/connect`
  (MCP `admin_connect_info`) return the bound URLs, the client key rule
  (`client_key.mode`/`sample`/`required_keys_count`, `mcp_requires_token`), counts and
  copy-paste snippets for Freehand, Claude Code, Cursor, the OpenAI SDK and generic MCP.
  No secret values: the admin token appears as a path + `cat` command, `[auth]
  data_tokens` as a count only. The data plane and MCP plane are stated separately: in
  required data mode data-plane snippets show `<your data_token>` while MCP snippets keep
  the `atomic-router-local` sample unless `[mcp] require_token = true` (D231). The CLI
  always prints an `MCP auth` line (`require_token = true` → data token; else any key).
- OpenAI-compatible clients: base `http://127.0.0.1:8787/v1`, any key
  (`atomic-router-local` by default). Anthropic / Claude Code:
  `ANTHROPIC_BASE_URL=http://127.0.0.1:8787 ANTHROPIC_AUTH_TOKEN=atomic-router-local`.
  MCP: `http://127.0.0.1:8788/mcp`.
- The injected system prompt tells every chat model the MCP URL, the bundled skills and
  `search_tool`; `[system_prompt]` configures or disables it.

## Provider keys and catalog sync

Set a provider plugin's key with `admin_settings_set` (REST
`PUT /api/v1/admin/settings/{plugin_id}/{name}` or MCP) or the admin UI Plugins →
<plugin> → Settings;
`admin_settings_list` shows masked values (`reveal=true` needs the admin bearer over REST
or, over MCP, the admin bearer / `[mcp] reveal_secrets = true`). **Setting a required key
on a dynamic plugin wakes the catalog sync immediately** (D185) — no
`admin_plugins_refresh` needed; `admin_plugins_refresh` is the blocking "Sync now" (a
dynamic install returns after hook/describe with `synced_at = 0` and syncs in the
background, D216). A
keyless sync is a no-op and the plugin stays due (D184): `Plugin.missing_settings` lists
the unset required settings (`[]` when satisfied) and the admin UI shows "Needs api_key".
Records carry `missing_settings`, `models_count`, `entries_count`, `synced_at`,
`sync_error`. Plugin installs, dependencies, refresh and remove:
`skill://router/atomic-router-plugins/SKILL.md`.

## Models (standardized APIs)

1. `GET /v1/models` lists the canonical model names of every standardized surface (chat,
   realtime, decision, audio, embedding) — OpenAI shape, or Anthropic shape when
   `anthropic-version` or `x-api-key` is present. `?include=pricing,aliases` adds each
   model's effective input/output price per million tokens (cheapest target) and alias
   names; `?surface=chat|realtime|decision|audio_tts|audio_stt|embedding` (repeatable or
   comma-separated) filters to those surfaces (unknown → 400 `invalid_request`, D202).
2. Pick a model name and call its surface:
   - chat: `POST /v1/chat/completions` (OpenAI Chat), `POST /v1/responses` (OpenAI
     Responses), `POST /v1/messages` (Anthropic Messages)
   - images: `POST /v1/images/generations` (OpenAI Images shape → a catalog media entry)
   - embeddings: `POST /v1/embeddings`
   - audio: `POST /v1/audio/speech` (TTS), `POST /v1/audio/transcriptions` (STT, multipart)
   - decisions: `POST /v1/decisions`
   - realtime: `GET /v1/realtime?model=<name>` (WebSocket, OpenAI Realtime events)

Every provider declaring the same model name joins one price-sorted fallback chain; the
router fails over on any failure before the commit point (first response event written to
the client) — error, timeout, trap, missing setting, or an in-band provider stream error
event before commit (D56, D188) — and returns every response with `X-Request-Id`; after
commit errors are in-protocol. `/v1/responses` takes `input` (string or array), not
`messages`; missing required fields are a local 400 `invalid_request` (e.g. a chat-shaped
body sent to `/v1/responses` names `input` and suggests `/v1/chat/completions`, and
`/v1/messages` needs `max_tokens`).

```sh
curl -sS http://127.0.0.1:8787/v1/chat/completions -H 'Content-Type: application/json' \
  -d '{"model":"<model>","messages":[{"role":"user","content":"Say hi"}],"max_tokens":16}'
# /v1/responses takes {"model","input":"Say hi","max_output_tokens":16}; /v1/messages
# takes {"model","max_tokens":16,"messages":[...]} plus header anthropic-version.
```

Rate limiting is 429 `rate_limited` with `Retry-After` seconds; an upstream pass-through
error is `provider_error` with `X-Atomic-Router-Provider: <plugin_id>` on data-plane
responses and `details.provider` in admin/MCP JSON; the budget check validates `model`
first (bad model still 400/404 even over budget), then 429 `budget_exceeded`; a missing
setting error names the admin UI Plugins page and `admin_settings_set`.

**Aliases (D72, D187, D200).** `admin_aliases_set {alias, target}` renames every model row
declared `alias` to `target` in the same transaction, so requests for either name resolve
to `target` and rows from different providers or model families join one price-sorted
chain that fails over before commit — visible immediately, with no refresh. An alias may
shadow a real model name (the alias wins; the shadowed name stops being canonical);
`admin_aliases_remove` restores the rows' names and splits the chains immediately.
`target` must be an existing canonical name that is not itself an alias key and
`alias != target` (errors name the fix; unknown models point at `/v1/models` and
`search_tool`); a dangling alias stays stored and returns 404 `unknown_model`. Alias
names match `[A-Za-z0-9._:/-]{1,100}` — `/` lets you shadow a real model such as
`openai/gpt-4o-mini → mistralai/mistral-nemo` (REST path `/aliases/openai%2Fgpt-4o-mini`,
D200).

## Tools and media (MCP)

Opaque tools and media entries are MCP tools, not `/v1/models` rows:
- `search_tool` with `{"query": "..."}` (optional `limit`, 1..50) searches the catalog:
  query words (stopwords/1-char dropped) become FTS5 OR terms (4+ chars prefix, shorter
  tokens exact), ranking known-price entries first, then weighted bm25 (name/tags over
  description), price, name; zero results add a `hint` (D204, D242). `results[].name`
  is the registered tool name; each result carries its effective `price` (`{currency,
  rules}`) and `sort_price` (USD per canonical call) (`admin_tools_search` same fields).
- `tools/call` with `{"name": "<name>", "arguments": {...}}` runs the entry and enforces
  `[limits] budget_usd` (`budget_exceeded` tool error; `search_tool`/admin are free, D215).
  Resolution:
  exact/normalized registered `mcp_name`, then provider-qualified `<short>:<local_name>`
  (e.g. `fal:image_generate`; `<short>` = `local:<stem>` stem or GitHub asset stem minus
  `.wasm` and `atomic_router_provider_`), then a unique declared name; ambiguity lists
  priced-first candidates and a resolvable example; unknown names suggest closest and
  point at `search_tool`/`/v1/models` (D201).
- `tools/list` order: `search_tool`, then the 39 `admin_*` tools sorted by name, then
  catalog entries by `mcp_name`, 100 per page (cursor = last name). Catalogs are dynamic
  (D147): a new model/tool appears without a new plugin version.
- **MCP Streamable HTTP.** `POST /mcp` only (`GET /mcp`, `GET /mcp/` → 405 `Allow: POST`);
  every request sends `Accept: application/json, text/event-stream` (else 406) and a
  `Content-Type: application/json` body. `initialize` negotiates `2025-11-25` (also when
  offered `2026-07-28`, which has no handshake); 2026-07-28 clients send
  `MCP-Protocol-Version: 2026-07-28`, `Mcp-Method`, `Mcp-Name` and `params._meta`. With
  `[mcp] require_token = true`, send `Authorization: Bearer <data token>` (401 otherwise).
  Example: `curl -sS http://127.0.0.1:8788/mcp -H 'Content-Type: application/json' -H
  'Accept: application/json, text/event-stream' -d '{...}'`.
- **Images endpoint.** `POST /v1/images/generations` with
  `{"model": "fal:image_generate", "prompt": "...", "size"?: "1024x1024", "response_format"?: "url"}`
  (qualified `<short>:<local_name>` when a bare name is ambiguous, e.g. `image_generate`
  exists in aimlapi and fal) maps onto the catalog media entry, returns
  `{"created", "data": [{"url"}]}`, and records an `image` request with its `media`
  attempt row and cost. Only `response_format: "url"` is supported.
- **fal media entries and prices.** Eight curated entries have static per-call estimates
  (`image_generate` $0.003, `image_edit` $0.06, `video_generate` $0.225, `video_get` free,
  `audio_tts` $0.004, `audio_stt` $0.004167, `upscale` $0.000575, `background_remove`
  $0.000575); the dynamic catalog appears as `fal_<endpoint>` entries with unknown price
  (`rules: []`); call `fal_schema` for an endpoint's input schema. Unknown price costs 0
  from rules (`sort_price` sentinel 1e30) unless the plugin reports `measures.usd`.
- **Media output on records.** Media invocations (`tools/call`, `/v1/images/generations`,
  chat tool loop) store the returned URLs/metadata (≤ 8 items, URL ≤ 2,048 chars) as
  `media_output`; `admin_records_get` returns it and the UI previews images/video/audio.
  Prompts are not stored.

**Tool names.** A plugin entry's declared `manifest.name` (for example `hirebase_estimate`)
is registered as a composite MCP name:
- local install `/abs/atomic_router_provider_hirebase.wasm` → `local_atomic_router_provider_hirebase__hirebase_estimate`
- GitHub install `github:org/repo:tag:asset.wasm` → `<org>_<repo>__<asset>__<declared name>`

Registered names are lowercase, chars outside `[a-z0-9_-]` become `_`, and names over 64
chars are truncated to 55 chars + `_` + 8 hex chars of sha256. `tools/list`, `search_tool`
and the chat `tools` merge return the **registered** name. `tools/call` resolves, in
order: the exact (or normalized) registered name, then the declared plugin-local name
(`hirebase_estimate`, `monid_run`, `arxiv_search`) when exactly one installed entry has
it. An ambiguous declared name returns an error listing every candidate registered name;
an unknown name suggests the closest registered names. `search_tool` with a partial name
is the reliable way to discover tools.

**Plugin skills.** Provider plugins bring their own skills at
`skill://<plugin-slug>/<skill>/SKILL.md` (`local_<wasm stem>` or
`github_<org>_<repo>__<asset>`); `skills/list` shows the canonical URI.

## Skills

The router serves Agent Skills over the MCP Skills extension: `skills/list` lists every
skill as `skill://<owner>/<skill>/SKILL.md` (owner `router` for the bundled skills), and
`skills/get` plus `resources/read` take that URI. Both also accept the short
`skill://<skill>/SKILL.md` (for example `skill://jobs/SKILL.md`) when exactly one owner
has that skill; an ambiguous short URI lists the candidate canonical URIs, and an unknown
URI suggests available ones. `skills/get` returns the manifest and `resources/read`
returns the file text.

Bundled router skills: `atomic-router` (this guide), `atomic-router-plugins` (sources,
registries, plugin updates, dynamic catalogs, dependencies/combo plugins, OAuth
settings, local dev), `atomic-router-security` (caveats, risks, secrets, registry trust,
OAuth tokens, what leaves the machine) and `add-a-plugin` (build and install a provider
module: contract 0.4.0, `oauth-config`, dynamic catalogs, `call-plugin`, conformance
kit). Read `atomic-router-security` before sending email or uploading a resume; read
`atomic-router-plugins` before installing/removing plugins; read `add-a-plugin` to write
one.

## Admin, records and costs

Thirty-nine admin operations, available as REST under `/api/v1/admin` (bearer token) and as MCP
`admin_*` tools (no admin token; any key unless `[mcp] require_token = true`, then a
configured data token) with the same JSON bodies and responses: `admin_plugins_list`,
`admin_plugins_get`, `admin_plugins_install`, `admin_plugins_remove`,
`admin_plugins_refresh`; `admin_settings_list`, `admin_settings_set`; `admin_aliases_list`,
`admin_aliases_set`, `admin_aliases_remove`; `admin_models_list`, `admin_models_set_price`,
`admin_models_reset_price`; `admin_tools_list`, `admin_tools_search`,
`admin_tools_set_price`, `admin_tools_reset_price`; `admin_records_list`,
`admin_records_get`, `admin_connect_info`; `admin_update_info`, `admin_update_check`,
`admin_update_apply`, `admin_update_ignore`; `admin_analytics_query`; plugin updates
`admin_plugins_updates`, `admin_plugins_updates_check`, `admin_plugins_update`,
`admin_plugins_update_all`; registries `admin_registries_list|get|add|remove|sync|plugins`;
OAuth `admin_plugin_oauth_start|status|complete|disconnect`. Anonymous usage
telemetry is design-only in v0.5.0 (no `admin_telemetry_*` ops). Lists are
`{"items": [...]}`; `SearchItem`
carries `price` and `sort_price`; `Record` carries `media_output` and `entry`; `Plugin`
carries `update` (`PluginUpdate | null`); errors are
`{"error": {"code", "message", "details"?}}` with `details.hint`/`example`/`docs` on
fixable admin/MCP errors (D264). Install sources: GitHub release URL, `file:/abs/path.wasm`, aliases
`github:<o>/<r>:<tag>:<asset>` and `/abs/path.wasm`, `registry:<id>` /
`registry:<o>/<r>:<id>`, `…/releases/latest/download/<asset>` (pinned); tags exact;
`replace` migrates an installed plugin (see the plugins skill). `oauth` settings are
connected, never set by value.

**Anything that can reach `/mcp` can call all `admin_*` tools** — treat `/mcp` as admin
access (a LAN bind exposes it; `[mcp] require_token = true` gates it with a data token);
the bearer token only gates REST. Admin REST needs `Content-Type: application/json` only
for non-empty bodies; plugin paths and `plugin_id?` take short refs (`fal`) including
`admin_plugins_refresh`; ids may be percent-encoded; `Record` adds `entry` (the tool name
for `mcp_tool` rows, D208).
`Plugin` records carry
`dependencies`, `missing_dependencies`, `catalog_ttl_s`, `synced_at`, `sync_error`,
`missing_settings`, `models_count`, `entries_count`; install resolves dependencies
recursively and `admin_plugins_remove` is 409 `conflict` with `details.dependents` unless
`force=true` (D148). A local plugin source that cannot be read or is not a wasm component
is a `400 invalid_request` (`details.field = "source"`).

**Secrets.** `admin_settings_list` returns secret values masked `"••••"` (`null` when
unset). `reveal=true` returns the plaintext value only:
- over REST (`GET /api/v1/admin/settings?reveal=true`) — the request has the admin bearer;
- over MCP — only when the MCP request carries `Authorization: Bearer <admin token>`, or
  the operator set `[mcp] reveal_secrets = true` in `config.toml`. Otherwise `reveal=true`
  over MCP is ignored and the value stays `"••••"`.

**Records, costs and budgets.** Every model/tool invocation is recorded: one `requests`
row plus `request_attempts` per failover attempt, model round, tool run and nested
`call-plugin` (dependency plugin id and cost). `admin_records_list` filters by model,
alias, plugin, kind and status, returns counts by model/alias/plugin plus remaining
budget, and REST `?format=csv` exports them; record detail shows `media_output` and the
estimated `prompt_breakdown`. Prices are editable per model/tool (`admin_*_set_price`);
`[limits] budget_usd`/`budget_period` rejects billable requests with 429
`budget_exceeded` before upstream (after validating the model) and caps MCP catalog
`tools/call` entries (tool error `budget_exceeded`, D215); stored error text is sanitized
and capped at 200 chars (D227). `[tools] merge = "matching"` with `merge_max = 32` bounds
the catalog tools merged into chat requests; the count is `X-Atomic-Router-Merged-Tools`.

**Health, metrics, exposure.** `GET /healthz` and `GET /readyz` work without a key on
every listener; `GET /metrics` (Prometheus text, aggregate counters, no secrets) is on
the admin listener. Rotate the admin token with `atomic-router rotate-admin-token` (the
old token stops working immediately; a missing/unreadable/malformed token file fails
closed with 401 + WARN, D222). Optional `[auth] data_tokens`, `[mcp]
require_token`, `[limits] rate_limit_rpm`, `[limits] budget_usd`/`budget_period` (`total`
sums retained records only, bounded by `[telemetry] retention_days`), `[cors]
allowed_origins` (also on `/mcp`; `rate_limit_rpm` covers `/mcp` too, D226) and `[mcp]
allowed_hosts` are in `config.toml`. State is private (0700
dirs, 0600 files incl. logs and plugin `/data`); backups are `router.sqlite3` (`.backup`),
`admin.token`, `config.toml` and `plugins/` incl. `data/` — a DB-only restore self-heals
missing modules from their recorded source id; plugin `hosts` entries cover both
`http-fetch` and `ws-connect` (a bare host matches any scheme and any port; a
`https://`/`http://`/`ws://`/`wss://` entry requires that scheme, D225). `docs/self-hosting.md`
covers exposure (LAN sample with `require_token`), Docker, backups and logs.

**Streaming keepalive and timeouts (D248).** Streaming chat sends headers immediately and
keepalives while the upstream is silent every `[timeouts] keepalive_ms` (15000; `0` =
off): Chat `: keepalive`, Responses `event: keepalive` / `{"type":"keepalive"}`,
Anthropic `event: ping` / `{"type":"ping"}` — not content, not a commit, do not reset
deadlines; no `[DONE]` after an error. Defaults: `first_event_ms` 2700000, `idle_ms`
2700000, `nonstream_ms` 1200000, `total_ms` 0 (unlimited), `connect_ms` 10000, others
unchanged; `0` disables, max 30 days. A descriptor model/manifest may set `timeout_ms`
(`0` = none); with `allow_request_override = true` the `x-atomic-router-{timeout,
first-event,idle,keepalive}-ms` headers apply. `details.deadline` names the key.

**Plugin updates, scale, OAuth (D265–D272).** `admin_plugins_updates` lists offered
updates (registry index = source; `github:` → `/releases/latest`; `local:` never);
`admin_plugins_updates_check` checks now; `admin_plugins_update` /
`admin_plugins_update_all` apply manually (settings, prices, `/data` survive).
`[update] plugin_check_interval_s` = 21600 (0 = manual; `enabled = false` disables).
`[registries] default` = `github:aimlapi/atomic-router-plugins` (add more with
`admin_registries_add`). `[limits]` bounds the wasm/component LRUs and the Wasmtime
precompiled cache (`<managed_dir>/cache/wasmtime`); boot is lazy from descriptor
snapshots; `/metrics` has cache/pool gauges. An `oauth` setting is always `null`; connect
with `admin_plugin_oauth_start`, the UI OAuth control, or `atomic-router auth <plugin>`
(discovery, DCR, PKCE S256, state/`iss`, `GET /oauth/callback` on the admin listener,
refresh with rotation, revocation). `ATOMIC_ROUTER_NO_BROWSER=1` never opens a browser —
paste the redirect URL into `admin_plugin_oauth_complete`; `admin_plugin_oauth_status`
never returns tokens.

**Updates and analytics (D247, D251); telemetry is planned (D250, D255).** `admin_update_info` reports the
update state (`status`, `latest`, `staged`, `ignored_version`); `admin_update_check`
checks now, `admin_update_apply` restarts into a staged update (202; exit 75 under the
service, `execv` in the foreground), `admin_update_ignore {version}` skips a version.
While an update is known, `search_tool` and `admin_connect_info` JSON carry `update
{available, current_version, version, staged, release_url, admin_url}` and successful
`tools/call` results carry `_meta["io.atomic-router/update"]`. **No telemetry is sent in
v0.5.0** (design-only, D255): the planned one-per-day anonymous snapshot
(`atomic_router.usage/1`) will go to a first-party collector with a public write-only
token (`atomic-router telemetry …` CLI is planned — no such subcommand exists in v0.5.0),
opt out with `DO_NOT_TRACK=1` / `[telemetry] enabled = false`; `docs/privacy.md` is the
plan. `admin_analytics_query` (REST `GET /api/v1/admin/analytics`,
`?format=csv`) aggregates tokens, cost, latency and errors over a UTC range: `source`
`requests|attempts`, `range` `24h|7d|30d|90d|all`, `bucket` `hour|day|week|month`,
`group_by` up to 2 whitelisted dims, `percentiles=p50,p95,p99` (raw window), `limit`
1..=500, `totals` over the whole filter.
