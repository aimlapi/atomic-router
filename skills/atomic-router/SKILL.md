---
name: atomic-router
description: Use the local atomic-router for LLM chat, realtime, decisions, audio, embeddings and MCP tools; find models and tools, call the admin API, and discover router skills.
---

# atomic-router

A local router on `127.0.0.1` with three listeners (defaults): data plane `:8787`,
MCP Streamable HTTP `:8788/mcp`, admin REST `:8789/api/v1/admin`. No API key is
required on the data or MCP plane; the admin REST plane needs
`Authorization: Bearer <token>` from `<managed_dir>/admin.token` (default
`~/.atomic-router/admin.token`).

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/aimlapi/atomic-router/main/install.sh | sh
```

The same script is published as a release asset at
`https://github.com/aimlapi/atomic-router/releases/latest/download/install.sh`. It detects
Linux x86_64 or macOS (x86_64/arm64), downloads the binary and `SHA256SUMS`, verifies the
checksum, and installs to `$HOME/.local/bin`. Environment variables:
`ATOMIC_ROUTER_VERSION` (release tag; default latest), `ATOMIC_ROUTER_INSTALL_DIR`
(install directory; default `$HOME/.local/bin`) and `ATOMIC_ROUTER_GITHUB_TOKEN` (private
forks; sent only to the GitHub base origin). Plugin install, sync and dependencies:
`skill://router/atomic-router-plugins/SKILL.md`.

## Models (standardized APIs)

1. `GET /v1/models` lists the canonical model names of every standardized surface
   (chat, realtime, decision, audio, embedding) — OpenAI shape, or Anthropic shape when
   `anthropic-version` or `x-api-key` is present. Add `?include=pricing,aliases` for each
   model's effective input/output price per million tokens (cheapest target) and the alias
   names that route to it; aliases are otherwise invisible in `/v1/models`.
2. Pick a model name and call its surface:
   - chat: `POST /v1/chat/completions` (OpenAI Chat), `POST /v1/responses` (OpenAI
     Responses), `POST /v1/messages` (Anthropic Messages)
   - images: `POST /v1/images/generations` (OpenAI Images shape → a catalog media entry)
   - embeddings: `POST /v1/embeddings`
   - audio: `POST /v1/audio/speech` (TTS), `POST /v1/audio/transcriptions` (STT, multipart)
   - decisions: `POST /v1/decisions`
   - realtime: `GET /v1/realtime?model=<name>` (WebSocket, OpenAI Realtime events)
   The router picks the cheapest matching provider, fails over before the first response
   event, and returns every response with an `X-Request-Id` header.

Request examples per chat wire format (`<model>` from `GET /v1/models`; `/v1/responses`
takes `input` — a string or an array of input items — not `messages`; missing required
fields are a local 400 `invalid_request`, e.g. a chat-shaped body sent to `/v1/responses`
names `input` and suggests `/v1/chat/completions`, and `/v1/messages` needs `max_tokens`):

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

## Tools and media (MCP)

Opaque tools and media entries are MCP tools, not `/v1/models` rows:
- `search_tool` with `{"query": "..."}` (optional `limit`, 1..50) searches the catalog;
  `results[].name` is the registered tool name, and each result carries its effective
  `price` (`{currency, rules}`) and `sort_price` (USD per canonical call) so you can pick
  the cheapest entry (`admin_tools_search` returns the same fields).
- `tools/call` with `{"name": "<name>", "arguments": {...}}` runs the entry.
- `tools/list` lists all catalog tools plus `search_tool` and the 19 `admin_*` tools,
  paginated 100 per page (large dynamic catalogs such as monid's 5,202 endpoints are many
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
  $0.000575); the full dynamic catalog appears as `fal_<endpoint>` entries with unknown
  price (`rules: []`) — call `fal_schema` for an endpoint's input schema. Unknown price
  means cost 0 from rules, `sort_price` sentinel 1e30; every result carries the effective
  `price`/`sort_price`.
- **Media output on records.** Media invocations (`tools/call` on a media entry,
  `/v1/images/generations`, media calls in the chat tool loop) store the returned URLs and
  metadata (at most 8 items) as `media_output` on the request record; `admin_records_get`
  returns it and the admin UI record detail previews images/video/audio. Prompts are not
  stored.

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

## Admin

There are 19 admin operations, available both as REST under `/api/v1/admin` (bearer
token from `<managed_dir>/admin.token`) and as MCP `admin_*` tools (no token) with the
same JSON bodies and responses: `admin_plugins_list`, `admin_plugins_get`,
`admin_plugins_install`, `admin_plugins_remove`, `admin_plugins_refresh`;
`admin_settings_list`, `admin_settings_set`; `admin_aliases_list`, `admin_aliases_set`,
`admin_aliases_remove`; `admin_models_list`, `admin_models_set_price`,
`admin_models_reset_price`; `admin_tools_list`, `admin_tools_search`,
`admin_tools_set_price`, `admin_tools_reset_price`; `admin_records_list`,
`admin_records_get`. Lists are `{"items": [...]}`; `SearchItem` carries `price` and
`sort_price`; `Record` carries `media_output` (URLs/metadata of media outputs, `null`
when none); errors are `{"error": {"code", "message", "details"?}}`.

**Anything that can reach `/mcp` can call all `admin_*` tools** — it is the any-key plane,
so treat `/mcp` as admin access; the bearer token only gates REST. `Plugin` records carry
`dependencies`, `missing_dependencies`, `catalog_ttl_s`, `synced_at`, `sync_error`; install
resolves dependencies recursively and `admin_plugins_remove` is 409 `conflict` with
`details.dependents` unless `force=true` (D148). Alias names are
`[A-Za-z0-9._:-]{1,100}` (no `/`). A local plugin source that cannot be read or is not a
wasm component is a `400 invalid_request` (`details.field = "source"`).

**Secrets.** `admin_settings_list` returns secret values masked `"••••"` (`null` when
unset). `reveal=true` returns the plaintext value only:
- over REST (`GET /api/v1/admin/settings?reveal=true`) — the request has the admin bearer;
- over MCP — only when the MCP request carries `Authorization: Bearer <admin token>`, or
  the operator set `[mcp] reveal_secrets = true` in `config.toml`. Otherwise `reveal=true`
  over MCP is ignored and the value stays `"••••"`.

**Health and metrics.** `GET /healthz` (`{"status":"ok"}`) and `GET /readyz`
(`{"status":"ready"}`/`503`) work without a key on every listener; `GET /metrics`
(Prometheus text, aggregate counters, no secrets) is on the admin listener. Admin ops log
one INFO `admin op` line; rotate the admin token with `atomic-router rotate-admin-token`
(the old token stops working immediately). Optional `[auth] data_tokens`,
`[limits] rate_limit_rpm` and `[cors] allowed_origins` harden the data plane and
`[limits] budget_usd`/`budget_period` caps spend (429 `budget_exceeded` before upstream;
`admin_records_list` returns the remaining budget and counts by model/alias/plugin; REST
`/api/v1/admin/records?format=csv` exports records) and `[mcp] allowed_hosts` widens the
MCP `Host` allowlist for LAN hostnames (IP literals work
on a `0.0.0.0` bind out of the box). `[tools] merge = "matching"` (default) with
`merge_max = 64` bounds the catalog tools added to chat requests; nested `call-plugin`
calls appear as attempt rows on the same request with the dependency's plugin id and cost.
