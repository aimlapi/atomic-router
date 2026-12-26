# Glossary — the code's names

One word, one meaning, at every layer (D54). A word in *italics* is an obsolete name seen in
early ADRs (which are append-only).

| Term | Meaning |
| --- | --- |
| **Provider** | The upstream service (OpenAI, Anthropic, a media API, a tool service). |
| **Provider module** = **plugin** | The WebAssembly component that carries one provider's connector, models, tools, skills and prices. The only extension point (D23). A **combo plugin** is a plugin whose tools compose other plugins through declared dependencies (D148). *Provider* is not a synonym. |
| **Surface** | A class of agent need: `chat`, `realtime`, `decision`, `audio_tts`, `audio_stt`, `embedding` (standardized) and the opaque entry kinds `tool`, `media`. Canonical token everywhere (SQLite, JSON, schema names); WIT enum variants are kebab-case (`audio-tts`, `audio-stt`) and map mechanically to snake_case (D95). |
| **Standardized surface** | A surface whose API follows an external spec exactly: OpenAI Chat Completions, OpenAI Responses, Anthropic Messages, OpenAI Realtime, Typesafe Decisions API, OpenAI audio, OpenAI embeddings, the `/v1/images/generations` OpenAI Images shim over a media entry (D143), the `/v1/models` listing. |
| **Opaque entry** | A tool or media model with no external spec: its manifest is the MCP tool definition, its call is single-in → single-out (D26, D30, D66). |
| **Wire format** | An API shape a client speaks natively: `openai_chat`, `openai_responses`, `anthropic_messages` (chat); `openai_realtime`; `openai_audio`; `openai_embeddings`; `decisions`; `openai_images`; `mcp`. Bedrock Converse is supported by Switchyard but not routed in v1 (D76). |
| **Normalized model** | The router-owned JSON request/event/response schema that `translation` decodes a wire format into and encodes back from (`spec/provider-contract.md`). Switchyard's Rust types stay inside `translation` (D75). |
| **System-prompt injection** | The configured router instruction (`[system_prompt]`, `inject_system_prompt`, D129) that `ingress` prepends as the first `role: system` message of every normalized chat request; idempotent, chat only. |
| **Catalog tool merge** | Adding catalog entries as chat `tools` (`merge_catalog_tools_with_mode`, D88, D140, D147, D205): `[tools] merge = "matching"` (default, stopword/whole-word matching), `"all"` or `"off"`, capped at `[tools] merge_max = 32` entries after filtering (`0` = uncapped); the count is returned in `X-Atomic-Router-Merged-Tools`. |
| **Prompt breakdown** | The estimated token split stored on chat request records (`prompt_tokens_router`, `prompt_tokens_merged_tools`, `prompt_tokens_client`; `ceil(serialized JSON chars / 4)`, D140) — estimates, not upstream tokenizer counts. |
| **Spend budget** | `[limits] budget_usd` per `budget_period` (`day`/`month` UTC or `total`, 0 = unlimited; D141); enforced in `ingress` before upstream, exceeding it → 429 `budget_exceeded`; `total` sums retained records only (`[telemetry] retention_days` bounds it). |
| **Descriptor** | What a module returns from `describe()`: contract, models, entries, skills, settings, hosts, dependencies, catalog TTL (D57, D147, D148); models and entry manifests may carry the optional `timeout_ms` (D248). |
| **Manifest** | An opaque entry's MCP tool definition fragment: `name` (plugin-local), `description`, `input_schema`, `output_schema?`, `tags`, `price`, optional `timeout_ms` (D248). Its **registered MCP name** is the composite tool name (D64). |
| **Model name** (canonical) | The bare name clients ask for (`claude-sonnet-5.5`), after aliases; `/v1/models` lists these (D14, D72). |
| **Declared name** | The model name a plugin puts in its descriptor, before aliases. |
| **Alias** | A single-step rename `alias → target` applied before catalog lookup (D72); names match `[A-Za-z0-9._:/-]{1,100}` — `/` lets an alias shadow a canonical model such as `openai/gpt-4o-mini` (D200); routing metadata, listed in `/v1/models` only with `?include=aliases` (D141). |
| **Fallback chain** | The price-sorted list of targets that serve one canonical model name for a surface (`routing.plan(surface, model_name)`, D18, D56, D62, D91). |
| **Target** | One element of a chain: `(plugin_id, plugin_key, surface, declared_name, sort_price)` (D91). |
| **Commit point** | The boundary after which failures stop failing over and become in-protocol errors (D56, D248). Two of them for a stream: the **wire commit** (response headers sent — after it an error is an SSE error frame on HTTP 200, never followed by `[DONE]`) and the **content commit** (`content_committed`: the first real content/state frame queued; failover is still allowed until it). Keepalives move neither. |
| **Keepalive** | The SSE bytes a streaming response writes while the upstream is silent, every `[timeouts] keepalive_ms` (default 15 000): Chat `: keepalive\n\n`, Responses `event: keepalive\ndata: {"type":"keepalive"}\n\n`, Anthropic `event: ping\ndata: {"type":"ping"}\n\n` (D248). Not content, not a commit, no tokens, does not reset `first_event_ms` / `idle_ms`. |
| **`timeout_ms` (entry timeout)** | Optional descriptor field on a model or an entry manifest (`timeout-ms: option<u64>` in WIT): the attempt deadline of that entry, `0` = none, clamped to 30 days; absent → the surface's global `[timeouts]` key (D248). |
| **Request record** | One `requests` row per client operation that reaches a provider or runs a catalog tool, with `request_attempts` rows per attempt (D68) — including one row per nested `call-plugin` invocation (D148); chat rows carry the prompt breakdown, budget rejections are 0-attempt 429 `budget_exceeded` rows, media invocations carry `media_output` (D140, D141, D143). |
| **Media output** | `requests.media_output`: the JSON array of media URLs/metadata returned by a media invocation (MCP `tools/call` on a media entry, `POST /v1/images/generations`, media entries in the chat tool loop; up to 8 items, URL ≤ 2,048 chars), shown in the admin UI record detail (D143). |
| **Request id** | `requests.id`, UUIDv7, also the `X-Request-Id` response header (D54, D68). |
| **Setting** | A value a module declares (`string`, `secret`, `bool`, `number`, `url`) and reads with the host `get-setting` call; secret settings are API keys (D73). |
| **Managed directory** | `~/.atomic-router` — config, database, admin token, `run.json`, `updates/` (update state and staged binary), plugin modules, plugin data dirs, `logs/`, reserved `models/` (empty in v1); the planned usage telemetry `telemetry.json` is not in v0.4.0 (D255); dirs 0700, files 0600 (D71, D199, D247). |
| **Plugin data directory** | `plugins/<slug>/data/`, the single WASI preopen (`/data`) a module sees (D48, D57); holds a plugin's private state, including its catalog snapshot when it syncs (D147). |
| **Slug** | Directory-safe plugin key: `github_<org>_<repo>__<asset>` or `local_<stem>` (D77). |
| **Entry** (opaque) | A tool or media model row in `entries`, addressed by its registered MCP name; invoked with `entry = manifest.name` (D90). |
| **Admin operation** | One of the 25 annotated Rust functions that generate an `/api/v1/admin` route and an `admin_*` MCP tool (D37, D63): 20 configuration/records ops, 4 update ops and 1 analytics op (D247, D251); three telemetry ops are planned (D255). |
| **Admin UI** | The embedded SolidJS + Tailwind SPA (`ui/dist`, crate `atomic-router-admin-ui`) served on the admin listener outside `/api/v1/admin`; covers all 25 admin operations (D131, D132, D190), a Connect page with copy-paste Freehand commands, the MCP-is-admin warning and the required-mode `<your data_token>` placeholder (D191, D209), a static help map for the eight shipped plugins, records entry names, a first-run checklist and login token guidance (D210), and shows plugin dependencies/missing state and sync status (D147, D148). |
| **Router error** | The closed `RouterError` kinds (`code` = kind, provider errors excepted) and per-listener envelopes (D67, D81). |
| **WIT** | WebAssembly Interface Types — the component-model interface definition language the provider contract is written in (D57); package `atomic-router:provider@0.4.0` since D257 (0.2.0 in D147–D256). |
| **WASI** | WebAssembly System Interface — capability-based host APIs; default-deny, one filesystem preopen (`/data`), outbound HTTP only via the host `http-fetch` call (D31, D57, D85). |
| **FTS5 / BM25** | SQLite's full-text virtual table and its ranking function; the whole of v1 `search_tool` (D70). |
| **SEP-2640** | The MCP Skills extension (`io.modelcontextprotocol/skills`): `skills/list`, `skills/get`, `resources/read` on `skill://…` URIs (D41). |
| **Hook (`install`)** | The module export called once after install, before the plugin is active (D48, D57, D77). |
| **GPT-Live** | The realtime family (formerly *Grok Live* in D26/D38) adapted by a module into OpenAI Realtime (D42, D44, D54). |
| **Hirebase plugin** | The `hirebase` tool provider module (`crates/provider-hirebase`, D130): sixteen `hirebase_*` opaque tools over Hirebase (`https://api.hirebase.org`, including `hirebase_contacts` for the Hiring Manager API, D172) plus the bundled `hirebase` skill (renamed from `jobs` in D151). |
| **Jobs API** | The job-hunt workflow: the bundled `jobs` skill shipped by the `jobs` combo plugin (D151) chaining `jobs_*` tools — interview → profile → resume → estimate → search → match → contacts → send. Supersedes the `jobs` provider module of D128 and the Hirebase workflow skill of D130. Not a standard surface, not a provider name. |
| **Dynamic catalog** | A plugin's exposed models/entries/pricing taken from the provider's live list: `sync()` writes a JSON snapshot under `/data`, `describe()` returns it, `catalog_ttl_s > 0` declares the TTL (D147). The default for new plugins. |
| **Catalog snapshot** | The plugin-owned `/data` file a `sync()` writes atomically and `describe()` reads; never read by the host (D147). |
| **Sync (`sync`)** | The provider interface export that fetches the live list and rewrites the snapshot under `sync_ms`; failure keeps the snapshot and sets `sync_error` (D147). Named `sync` in WIT and `sync()` in prose; the `sync` helper verb is *to sync*. |
| **Catalog TTL (`catalog_ttl_s`)** | Descriptor seconds before a non-zero TTL makes the host call `sync()` again (install, admin refresh, background loop); 0 = static (D147). |
| **Dependency** | A plugin id in `descriptor.dependencies` — `github:<org>/<repo>:<tag>:<asset>`, `github:<org>/<repo>:<asset>` or `local:<stem>` (D148). |
| **`call-plugin`** | The host import a plugin uses to invoke a declared dependency's catalog entry or model with the same normalized envelopes as `invoke` (D148). |
| **Nested call** | One `call-plugin` invocation; recorded as a `request_attempts` row on the caller's request, with the dependency's plugin id and cost (D148). |
| **Atomic Mail plugin** | The `atomic-mail` tool provider module (`crates/provider-atomic-mail`, D149): the hosted Atomic Mail MCP server's 14 tools as dynamic `mail_*` entries plus the bundled `atomic-mail` skill. |
| **Jev plugin** | The `jev` decision provider module (`crates/provider-jev`, D150): TypeSafe System One (`/v1/systemone`, `/v1/models`) on the decision surface with `noul`/`choice`/`score`/`box` questions. |
| **Jobs plugin** | The `jobs` combo plugin (`crates/provider-jobs`, D151): six `jobs_*` tools and the bundled `jobs` skill over the `hirebase`, `atomic-mail` and `jev` dependencies. |
| **Catalog** | Not a resource noun: the models and tools lists derived from descriptors (D54). |
| **Keys** | Not a resource noun: settings of kind `secret` (D54). |
| **Runtime address file** | `<managed_dir>/run.json` `{pid, started_at, data, mcp, admin, version}` with the actual bound addresses (0600, written at boot, removed on clean shutdown); `atomic-router connect` and `service status` read it (D196). |
| **MCP token auth (`[mcp] require_token`)** | Opt-in MCP-plane auth: when true (`[auth] data_tokens` non-empty), every `/mcp` request (`initialize` included) must carry `Authorization: Bearer <token>` or `x-api-key: <token>` matching `[auth] data_tokens`, else 401 `unauthorized`; `admin_connect_info.mcp_requires_token` reports it (D211). |
| **`Record.entry`** | On `admin_records_list` / `admin_records_get`: the first non-null attempt `entry` (plugin-local tool name) for `kind = "mcp_tool"` rows, `null` otherwise (D208). |
| **Update task** | The background self-update loop (`crates/update`): GitHub release check (stable web redirect / prerelease REST + ETag), signed staged binary, apply/restart (exit 75 under a service supervisor, `execv` in the foreground), crash-loop guard, default-plugin refresh (D247). |
| **Staged update** | A verified release binary in `<managed_dir>/updates/<version>/` (minisign-verified `SHA256SUMS`, SHA-256, `--version` check) waiting for an explicit `admin_update_apply` / UI **Restart & update** (D247). |
| **`UpdateInfo`** | The admin op response of `admin_update_info` / `admin_update_check` / `admin_update_ignore`: `current_version`, `status`, `latest`, `staged`, `download`, `ignored_version`, `last_error`, ... (D247; `spec/data-shapes.md` section 6). |
| **Telemetry snapshot** | Planned anonymous `atomic_router.daily` event (schema `atomic_router.usage/1`): allowlist payload <= 2 KiB, one per install per 24 h, first-party collector with `json` default; design-only in v0.4.0 (nothing is sent; D250, D255; `docs/privacy.md`). |
| **Usage rollup** | One of the two hourly aggregate tables (`analytics_requests_hourly`, `analytics_attempts_hourly`, migration 0005) upserted in the request-insert transaction and read by the analytics op (D251). |
| **Analytics op** | `admin_analytics_query` / `GET /api/v1/admin/analytics`: the structured (whitelisted dimensions/metrics/filters, no raw SQL) usage query over the rollups, with CSV export and opt-in percentiles (D251). |
| **Descriptor snapshot** | The canonical `descriptor_json` + `descriptor_hash` persisted in `plugins` (migration 0010); trusted on boot when the hash, the module sha256 and the contract match, so readiness skips `describe()` and restores the catalog without compiling wasm (D268). |
| **Component cache** | Bounded count + byte LRU of compiled components (`Arc<Compiled>`, eviction-safe because `InstancePre` keeps the component alive) in `provider-host/src/pool.rs` (D267). |
| **Precompiled cache** | Wasmtime's on-disk compiled-artifact cache under `<managed_dir>/cache/wasmtime` (`precompiled_cache`, soft limit `precompiled_cache_mib`) (D267, D269). |
| **Descriptor sweep** | Background pass (`descriptor_sweep_interval_s`, bounded by `catalog_sync_concurrency`) describing active plugins whose descriptor snapshot is missing/stale (D268). |


- **OAuth setting** — a plugin setting of kind `oauth`; its operator value is always
  `null`, and the host injects the current access token into the settings snapshot
  (`get_setting("oauth")`). D270, D272.
- **oauth-config** — the descriptor `oauth` record (contract 0.4.0): setting name, flow,
  scopes, resource, endpoints, client id/auth, redirect override, extra authorize params.
  D270.
- **OAuth flow** — one pending authorization (authorization-code, device-code or
  client-credentials) recorded in `oauth_flows` with its `state`, PKCE verifier, endpoints
  and expiry. D271.
- **Grant** — one stored connection in `oauth_grants`: client registration, tokens,
  expiry, scope, status (`connected` | `needs_reauth`). D271.
- **Device code** — RFC 8628 flow: `user_code` + verification URI, lazy token-endpoint
  polling from `status`. D271.
- **Paste redirect** — completing an authorization-code flow by pasting the full redirect
  URL into `admin_plugin_oauth_complete` (SSH / another machine). D271, D272.
