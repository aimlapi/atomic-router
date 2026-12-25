---
name: atomic-router
description: Use the local atomic-router for LLM chat, realtime, decisions, audio, embeddings and MCP tools; install and start it as a service, connect a client, set provider keys, find models and tools, call the admin API, and discover router skills.
---

# atomic-router

A local router on `127.0.0.1` with three listeners (defaults): data plane `:8787`, MCP
Streamable HTTP `:8788/mcp`, admin REST `:8789/api/v1/admin` + admin UI `:8789/`. The
data and MCP planes accept any client key or none unless `[auth] data_tokens` is set
(then a data-plane request must send `Authorization: Bearer <token>` or
`x-api-key: <token>` matching one configured token; paste `atomic-router-local`
otherwise). The admin REST plane needs `Authorization: Bearer <token>` from
`<managed_dir>/admin.token` (default `~/.atomic-router/admin.token`).

## Install, service, ports

```sh
curl -fsSL https://raw.githubusercontent.com/aimlapi/atomic-router/main/install.sh | sh
```

The same script is a release asset at
`https://github.com/aimlapi/atomic-router/releases/latest/download/install.sh`. It detects
Linux x86_64 or macOS (x86_64/arm64), downloads the binary and `SHA256SUMS`, verifies the
checksum, installs to `$HOME/.local/bin` (step lines, download progress bar on a
terminal), then runs `atomic-router service install` by default so the router starts now
and on every login (`ATOMIC_ROUTER_NO_SERVICE=1` skips that step). Env vars:
`ATOMIC_ROUTER_VERSION` (release tag; default latest), `ATOMIC_ROUTER_INSTALL_DIR`
(default `$HOME/.local/bin`), `ATOMIC_ROUTER_GITHUB_TOKEN` (private forks; sent only to
the GitHub base origin). First boot writes `~/.atomic-router/{config.toml,admin.token,router.sqlite3}`
and installs the eight shipped plugins.

- **Service:** `atomic-router service install|status|start|stop|restart|uninstall`
  (macOS LaunchAgent, Linux systemd user unit; `--config` is respected; `uninstall`
  stops, removes the unit and keeps config and data). Service logs live in
  `~/.atomic-router/logs/`. `atomic-router --help` documents config discovery, listeners,
  flags and the service commands.
- **Ports:** `[listen]` defaults `127.0.0.1:8787/8788/8789`; port `0` is OS-assigned. If a
  configured address cannot be bound (busy port, privileged port, bad host) the router
  logs a WARN and binds the same host on an OS-assigned port instead; boot fails only if
  that also fails. The readiness line on stderr is
  `listening data=<addr> mcp=<addr> admin=<addr>` and every self-reference (prompt MCP
  URL, MCP Host allowlist, connect) uses those actual bound addresses. Per-run overrides:
  `--data-addr host:port`, `--mcp-addr`, `--admin-addr` (validated like `[listen]`, not
  written to config or the service unit).

## Connect a client

- Admin UI → **Connect** (`http://127.0.0.1:8789/connect`), the CLI
  `atomic-router connect` (prints live values from the running router, or configured URLs
  and a start hint when unreachable), or `GET /api/v1/admin/connect` (MCP
  `admin_connect_info`) return the bound URLs, the client key rule and copy-paste snippets
  for Freehand, Claude Code, Cursor, the OpenAI SDK and generic MCP. No secret values:
  the admin token appears as a path + `cat` command, `[auth] data_tokens` as a count only.
- OpenAI-compatible clients: base `http://127.0.0.1:8787/v1`, any key
  (`atomic-router-local` by default). Anthropic / Claude Code:
  `ANTHROPIC_BASE_URL=http://127.0.0.1:8787 ANTHROPIC_AUTH_TOKEN=atomic-router-local`.
  MCP: `http://127.0.0.1:8788/mcp`.
- The injected system prompt tells every chat model the MCP URL, the bundled skills and
  `search_tool`; `[system_prompt]` configures or disables it.

## Provider keys and catalog sync

Set a provider plugin's key with `admin_settings_set` (REST
`PUT /api/v1/admin/settings/{plugin_id}/{name}` or MCP) or the admin UI Settings page;
`admin_settings_list` shows masked values (`reveal=true` needs the admin bearer over REST
or, over MCP, the admin bearer / `[mcp] reveal_secrets = true`). **Setting a required key
on a dynamic plugin wakes the catalog sync immediately** (D185) — no
`admin_plugins_refresh` needed; `admin_plugins_refresh` is the explicit "Sync now". A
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
   names; aliases are otherwise invisible.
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
curl -sS http://127.0.0.1:8787/v1/chat/completions \
  -H 'Content-Type: application/json' \
  -d '{"model":"<model>","messages":[{"role":"user","content":"Say hi"}],"max_tokens":16}'

curl -sS http://127.0.0.1:8787/v1/responses \
  -H 'Content-Type: application/json' \
  -d '{"model":"<model>","input":"Say hi","max_output_tokens":16}'

curl -sS http://127.0.0.1:8787/v1/messages \
  -H 'Content-Type: application/json' \
  -H 'anthropic-version: 2023-06-01' \
  -d '{"model":"<model>","max_tokens":16,"messages":[{"role":"user","content":"Say hi"}]}'
```

**Aliases (D72, D187).** `admin_aliases_set {alias, target}` renames every model row
declared `alias` to `target` in the same transaction, so requests for either name resolve
to `target` and rows from different providers or model families join one price-sorted
chain that fails over before commit — visible immediately, with no refresh. An alias may
shadow a real model name (the alias wins; the shadowed name stops being canonical);
`admin_aliases_remove` restores the rows' names and splits the chains immediately.
`target` must be an existing canonical name that is not itself an alias key and
`alias != target`; a dangling alias stays stored and returns 404 `unknown_model`. Alias
names match `[A-Za-z0-9._:-]{1,100}` (no `/`).

## Tools and media (MCP)

Opaque tools and media entries are MCP tools, not `/v1/models` rows:
- `search_tool` with `{"query": "..."}` (optional `limit`, 1..50) searches the catalog;
  `results[].name` is the registered tool name, and each result carries its effective
  `price` (`{currency, rules}`) and `sort_price` (USD per canonical call) so you can pick
  the cheapest entry (`admin_tools_search` returns the same fields).
- `tools/call` with `{"name": "<name>", "arguments": {...}}` runs the entry.
- `tools/list` lists all catalog tools plus `search_tool` and the 20 `admin_*` tools,
  paginated 100 per page (large dynamic catalogs such as monid's ~5,300 endpoints are many
  pages — use `search_tool` to pick one). Catalogs are dynamic: plugins sync their
  provider's live list into a snapshot (D147); a new model/tool appears without a new
  plugin version.
- **MCP Streamable HTTP header.** Every `POST /mcp` must send
  `Accept: application/json, text/event-stream` (a `GET /mcp` stream needs
  `Accept: text/event-stream`). With only `application/json` or no `Accept`, the server
  returns HTTP 406 `Not Acceptable: Client must accept both application/json and
  text/event-stream`. `curl` example:
  `curl -sS http://127.0.0.1:8788/mcp -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' -d '{...}'`.
- **Images endpoint.** `POST /v1/images/generations` with
  `{"model": "<media entry, e.g. image_generate>", "prompt": "...", "n"?: 1, "size"?: "1024x1024", "response_format"?: "url"}`
  maps onto the catalog media entry named by `model` (registered `mcp_name` or unique
  declared name), returns `{"created", "data": [{"url"}]}`, and records an `image` request
  with its `media` attempt row and cost. Only `response_format: "url"` is supported.
- **fal media entries and prices.** Eight curated entries have static per-call estimates
  (`image_generate` $0.003, `image_edit` $0.06, `video_generate` $0.225, `video_get` free,
  `audio_tts` $0.004, `audio_stt` $0.004167, `upscale` $0.000575, `background_remove`
  $0.000575); the dynamic catalog appears as `fal_<endpoint>` entries with unknown price
  (`rules: []`); call `fal_schema` for an endpoint's input schema. Unknown price costs 0
  from rules (`sort_price` sentinel 1e30) unless the plugin reports `measures.usd`.
- **Media output on records.** Media invocations (`tools/call` on a media entry,
  `/v1/images/generations`, media calls in the chat tool loop) store the returned URLs and
  metadata (≤ 8 items, URL ≤ 2,048 chars) as `media_output` on the request record;
  `admin_records_get` returns it and the admin UI record detail previews images/video/audio.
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
`skill://<plugin-slug>/<skill>/SKILL.md`; the owner slug is `local_<wasm file stem>` for
a local install (for example `skill://local_atomic_router_provider_hirebase/hirebase/SKILL.md`)
and `github_<org>_<repo>__<asset>` for a GitHub install. `skills/list` shows the exact
canonical URI.

## Skills

The router serves Agent Skills over the MCP Skills extension: `skills/list` lists every
skill as `skill://<owner>/<skill>/SKILL.md` (owner `router` for the bundled skills), and
`skills/get` plus `resources/read` take that URI. Both also accept the short
`skill://<skill>/SKILL.md` (for example `skill://jobs/SKILL.md`) when exactly one owner
has that skill; an ambiguous short URI lists the candidate canonical URIs, and an unknown
URI suggests available ones. `skills/get` returns the manifest and `resources/read`
returns the file text.

Bundled router skills: `atomic-router` (this guide), `atomic-router-plugins` (GitHub ids,
default plugins, dynamic catalogs, dependencies/combo plugins, local dev),
`atomic-router-security` (caveats, risks, secrets, what leaves the machine) and
`add-a-plugin` (build and install a provider module: contract 0.2.0, dynamic catalogs,
`call-plugin`, conformance kit). Read `atomic-router-security` before sending email or
uploading a resume; read `atomic-router-plugins` before installing/removing plugins; read
`add-a-plugin` to write one.

## Admin, records and costs

Twenty admin operations, available as REST under `/api/v1/admin` (bearer token) and as MCP
`admin_*` tools (no token) with the same JSON bodies and responses: `admin_plugins_list`,
`admin_plugins_get`, `admin_plugins_install`, `admin_plugins_remove`,
`admin_plugins_refresh`; `admin_settings_list`, `admin_settings_set`; `admin_aliases_list`,
`admin_aliases_set`, `admin_aliases_remove`; `admin_models_list`, `admin_models_set_price`,
`admin_models_reset_price`; `admin_tools_list`, `admin_tools_search`,
`admin_tools_set_price`, `admin_tools_reset_price`; `admin_records_list`,
`admin_records_get`, `admin_connect_info`. Lists are `{"items": [...]}`; `SearchItem`
carries `price` and `sort_price`; `Record` carries `media_output` (URLs/metadata of media
outputs, `null` when none); errors are `{"error": {"code", "message", "details"?}}`.

**Anything that can reach `/mcp` can call all `admin_*` tools** — it is the any-key plane,
so treat `/mcp` as admin access; the bearer token only gates REST. `Plugin` records carry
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
row plus `request_attempts` rows per failover attempt, model round, tool run and nested
`call-plugin` call (dependency plugin id and cost). `admin_records_list` filters by model,
alias, plugin, kind and status, returns counts by model/alias/plugin plus remaining
budget, and REST `?format=csv` (or `Accept: text/csv`) exports them; record detail shows
`media_output` and the estimated `prompt_breakdown` (router instruction / merged tools /
client). Prices are editable per model/tool (`admin_*_set_price`, reset to plugin default);
`[limits] budget_usd`/`budget_period` rejects billable requests with 429 `budget_exceeded`
before upstream. `[tools] merge = "matching"` (default) with `merge_max = 64` bounds the
catalog tools merged into chat requests.

**Health and metrics.** `GET /healthz` and `GET /readyz` work without a key on every
listener; `GET /metrics` (Prometheus text, aggregate counters, no secrets) is on the admin
listener. Rotate the admin token with `atomic-router rotate-admin-token` (the old token
stops working immediately). Optional `[auth] data_tokens`, `[limits] rate_limit_rpm`,
`[limits] budget_usd`/`budget_period`, `[cors] allowed_origins` and `[mcp] allowed_hosts`
are in `config.toml`; `docs/self-hosting.md` covers exposure, Docker, backups and logs.
