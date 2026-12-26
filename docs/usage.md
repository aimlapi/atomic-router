# Using atomic-router

Everything a user or agent does with a running router: connecting, calling the
standardized APIs, MCP tools, models, aliases and fallback, media, the admin UI and API,
records and costs, and the caveats. Operational topics (service mode, ports and fallback,
exposing beyond loopback, Docker, backups, logs) are in
[`self-hosting.md`](./self-hosting.md); plugin mechanics are in
[`plugins.md`](./plugins.md); caveats and risks are summarized here and detailed in
`skill://router/atomic-router-security/SKILL.md` and
[`spec/security.md`](../spec/security.md).

## 1. Listeners and URLs

| Listener | Default | What it serves |
| --- | --- | --- |
| data plane | `http://127.0.0.1:8787` | `/v1/chat/completions`, `/v1/responses`, `/v1/messages`, `/v1/embeddings`, `/v1/audio/speech`, `/v1/audio/transcriptions`, `/v1/decisions`, `/v1/images/generations`, `/v1/realtime`, `/v1/models`; `/healthz`, `/readyz` |
| MCP plane | `http://127.0.0.1:8788/mcp` | Streamable HTTP MCP (revision 2026-07-28, POST only — `GET /mcp` is 405 `Allow: POST`): catalog tools and media, `search_tool`, the 20 `admin_*` tools, skills, `instructions`; `/healthz`, `/readyz` |
| admin plane | `http://127.0.0.1:8789/` | embedded admin UI; REST `/api/v1/admin/*` (bearer token); `/healthz`, `/readyz`, `/metrics` |

Ports and paths live in `~/.atomic-router/config.toml` (defaults in
[`config/default.toml`](../config/default.toml)); pass `--config <path>` for another boot
file. A busy port falls back to an OS-assigned port on the same host (the readiness line
prints the actual addresses); override one run with `--data-addr`, `--mcp-addr`,
`--admin-addr`. At boot the actual bound addresses are written to
`<managed_dir>/run.json` (0600, removed on clean shutdown) — `atomic-router connect` and
`service status` read it. See
[`self-hosting.md`](./self-hosting.md#ports-fallback-and-the-readiness-line).

## 2. Connect clients

**Client API key rule.** The data and MCP planes accept any key or none by default
(D15). When `[auth] data_tokens` is non-empty, every data-plane request must carry
`Authorization: Bearer <token>` or `x-api-key: <token>` matching one configured entry.
The non-secret sample key is `atomic-router-local` — paste it whenever `[auth]
data_tokens` is empty; in required mode the data-plane snippets show the placeholder
`<your data_token>` instead (replace it with one of the configured tokens; only the count
is shown). The MCP plane is separate: `[mcp] require_token = true` (it requires non-empty
`[auth] data_tokens`) requires one of those same tokens on **every** `/mcp` request,
`initialize` included — missing/wrong is HTTP 401 `unauthorized` in the OpenAI envelope;
otherwise `/mcp` stays any-key and its snippets keep the `atomic-router-local` sample even
when the data plane requires a data token. `admin_connect_info.mcp_requires_token`
reports the flag and `client_key.note` states both planes.

**Admin token rule.** Only the admin REST API (including `GET /api/v1/admin/connect`) requires
`Authorization: Bearer <token>` from `<managed_dir>/admin.token` (default
`~/.atomic-router/admin.token`, mode 0600). The admin UI asks for it at login. The
`admin_*` MCP tools need no admin token — anything that can reach `/mcp` can call them
unless `[mcp] require_token = true`, in which case a configured data token (which still
grants all 20 admin tools) is required.

**Where to get the exact URLs and snippets.**

- Admin UI → **Connect** page (`/connect`): bound data/MCP/admin/UI URLs with copy
  buttons, the client key card (separate `Data plane` and `MCP` badges: `any key accepted`
  or the required token count, and `MCP: data token required` only when `[mcp]
  require_token = true`), copyable snippets for Freehand, Claude Code, Cursor, the OpenAI
  SDK (Python/Node) and generic MCP JSON, the admin token path with a `cat <path>`
  command, and the bundled skill URIs. The Freehand sample picks a chat model from a
  plugin with all required settings configured and otherwise shows `<chat-model>` (set a
  provider key first).
- `atomic-router connect` in a terminal prints the same summary: it reads
  `<managed_dir>/run.json` and, when the recorded router is live, fetches
  `GET /api/v1/admin/connect` from its bound admin address (actual URLs, catalog counts,
  snippets); when `run.json` is absent or stale it probes `--admin-addr` first, then the
  configured admin listener and a stale `run.json`'s admin listener, and otherwise falls
  back to the configured (or `--*-addr` overridden) addresses with a note naming
  `run.json`, the readiness line and the Connect page. It always prints an `MCP auth` line
  (`[mcp] require_token = true` → a data token is required; otherwise any key) and never
  prints the admin token or data token values.
- `GET /api/v1/admin/connect` (MCP `admin_connect_info`) returns the same JSON
  (`client_key.mode`/`sample`/`required_keys_count`, `mcp_requires_token`, counts,
  snippets); 20th admin op (D190, D211). No secret values are ever returned.

**Point an agent at the router — nothing router-specific is required of it.**

- **Anthropic clients / Claude Code**: base URL `http://127.0.0.1:8787`, e.g.
  `ANTHROPIC_BASE_URL=http://127.0.0.1:8787 ANTHROPIC_AUTH_TOKEN=atomic-router-local claude`.
- **OpenAI-compatible clients**: base URL `http://127.0.0.1:8787/v1`, any API key (or a
  configured `[auth] data_tokens` value).
- **MCP clients**: add `http://127.0.0.1:8788/mcp` as a Streamable HTTP MCP server (any
  key or none, or a configured data token when `[mcp] require_token = true`). Raw HTTP
  clients must send `Accept: application/json, text/event-stream` on every `POST /mcp`;
  without both media types the server answers HTTP 406 `Not Acceptable: Client must
  accept both application/json and text/event-stream`. The endpoint is stateless POST
  only: `GET /mcp` (and `GET /mcp/`) answers 405 with `Allow: POST` and a JSON-RPC
  `-32601` message. Protocol negotiation follows rmcp/SEP-2567: `initialize` echoes
  `2025-11-25` when offered and answers `2025-11-25` when a client offers `2026-07-28`
  (that revision has no `initialize`; send `MCP-Protocol-Version: 2026-07-28` plus the
  `Mcp-Method`/`Mcp-Name` headers and `params._meta` instead).

## 3. Models and standardized surfaces

`GET /v1/models` lists the canonical model names of every standardized surface (chat,
realtime, decision, audio, embedding) — OpenAI shape, or Anthropic shape when
`anthropic-version` or `x-api-key` is present. Add `?include=pricing,aliases` for each
model's effective input/output price per million tokens (cheapest target) and the alias
names that route to it; aliases are otherwise invisible in `/v1/models`. Add
`?surface=chat|realtime|decision|audio_tts|audio_stt|embedding` (repeatable or
comma-separated) to list only models with a row on those surfaces — e.g.
`GET /v1/models?surface=chat`; an unknown surface is 400 `invalid_request`, an empty
value is ignored (D202). Media entries are not `/v1/models` rows — discover them with
`search_tool` (a fal-only install returns `[]`).

Pick a model name and call its surface:

- chat: `POST /v1/chat/completions` (OpenAI Chat), `POST /v1/responses` (OpenAI
  Responses), `POST /v1/messages` (Anthropic Messages)
- images: `POST /v1/images/generations` (OpenAI Images shape → a catalog media entry)
- embeddings: `POST /v1/embeddings`
- audio: `POST /v1/audio/speech` (TTS), `POST /v1/audio/transcriptions` (STT, multipart)
- decisions: `POST /v1/decisions`
- realtime: `GET /v1/realtime?model=<name>` (WebSocket, OpenAI Realtime events)

The router picks the cheapest matching provider, fails over before the first response event
and returns every response with an `X-Request-Id` header. Missing required fields are a
local 400 `invalid_request`: `/v1/responses` takes `input` (a string or an array of input
items) and never `messages` — a chat-shaped body sent to `/v1/responses` names `input` and
suggests `/v1/chat/completions`; `/v1/messages` needs `max_tokens`.

```sh
# OpenAI Chat Completions
curl -sS http://127.0.0.1:8787/v1/chat/completions \
  -H 'Content-Type: application/json' \
  -d '{"model":"<model>","messages":[{"role":"user","content":"Say hi"}],"max_tokens":16}'

# OpenAI Responses — `input` (string or array), not `messages`
curl -sS http://127.0.0.1:8787/v1/responses \
  -H 'Content-Type: application/json' \
  -d '{"model":"<model>","input":"Say hi","max_output_tokens":16}'

# Anthropic Messages
curl -sS http://127.0.0.1:8787/v1/messages \
  -H 'Content-Type: application/json' \
  -H 'anthropic-version: 2023-06-01' \
  -d '{"model":"<model>","max_tokens":16,"messages":[{"role":"user","content":"Say hi"}]}'
```

Unknown top-level fields survive in `extensions` and are re-emitted on the response;
model-specific reasoning controls (`reasoning_effort`, `reasoning`, `thinking`) travel
there too (D118). Every chat request carries a short injected router instruction as the
first system message — it names the MCP endpoint, the bundled skills and `search_tool`,
and is configurable or disableable under `[system_prompt]` in `config.toml` (D129). On a
LAN bind set `[system_prompt] mcp_url` to the URL agents should use: the derived URL
maps a wildcard bind (`0.0.0.0`/`::`) to loopback.

**Errors and attribution.** Rate limiting returns 429 `rate_limited` (`code`/`type` =
`rate_limited`) with a `Retry-After` header in whole seconds until the next fixed window
(`details.limit = "rate_limit_rpm"`, D203). An upstream error passed through as
`provider_error` names the provider: data-plane error responses carry
`X-Atomic-Router-Provider: <plugin_id>` and the admin/MCP error `details` has
`{provider}`. The spend cap validates `model` first (a bad/unknown model still gets its
400/404 even over budget), then 429 `budget_exceeded` on billable routes. Missing-setting
errors tell you to set the key in the admin UI (Plugins) or `admin_settings_set` (REST
`PUT /api/v1/admin/settings/<plugin_id>/<name>`).

## 4. Fallback, aliases and failover

- **Same-name chain.** Every provider that declares the same model name joins one
  fallback chain for that `(surface, model)` sorted by `sort_price` (cheapest first;
  ties by plugin id, then declared name). A plugin instance is keyed by its source id —
  reinstalling the same key with a new `api_key` replaces the old key (settings not named
  in the install map are kept); two keys for one provider need two local `.wasm` copies
  with distinct file names, whose same-name models join the chain and whose `plugin_id`
  appears on every attempt record (D141).
- **Failover** happens before the commit point (the first response event written to the
  client): any error, timeout, trap, missing setting, connect failure or an in-band
  provider stream error event before commit moves to the next target (D56, D188). After
  commit an error is in-protocol and does not fail over. Chain exhausted before commit →
  the last failure wins (502 for an in-band stream error, 504 timeout, 502 trap, 400
  configuration error, 503 overloaded).
- **Aliases** (`admin_aliases_set` / `admin_aliases_remove` or the admin UI Aliases page)
  are a single-step rename resolved once before planning (D72, D187): an alias `X → Y`
  renames every model row declared `X` to `Y` in the same transaction, so requests for
  `X` resolve to `Y` and rows from different providers or model families join one
  price-sorted chain that fails over before commit. An alias may shadow a real model name
  (the alias wins; the shadowed name stops being canonical) — removing the alias restores
  the rows' names and splits the chains immediately, with no refresh or cache
  invalidation. `aliases_set` requires an existing canonical target that is not itself an
  alias key and `alias != target` (400 `invalid_request`, `details.field = "target"`);
  names match `[A-Za-z0-9._:/-]{1,100}` — `/` is allowed so you can shadow real catalogue
  names, e.g. alias `openai/gpt-4o-mini → mistralai/mistral-nemo` renames that model row
  (and its chain merge/failover), sent percent-encoded as `%2F` in the REST path (D200).
  A dangling alias stays stored and resolves to 404 `unknown_model`; the unknown-model
  message points at `/v1/models` and `search_tool` (D105, D200).

## 5. Tools and media over MCP

Opaque tools and media entries are MCP tools, not `/v1/models` rows:

- `search_tool` with `{"query": "..."}` (optional `limit`, 1..50) searches the catalog:
  the query is split into words, stopwords and 1-char tokens are dropped, and an FTS5 OR
  of prefix terms (4+ char tokens are prefixes, shorter tokens are exact so `cat` does
  not match `catalog`) ranks known-price entries first, then weighted bm25 (name and
  tags 8× description, so a name/tag match outranks a description-only match), then
  `sort_price`, then `mcp_name` (D204, D242); a zero-result response carries a `hint`.
  `results[].name` is the registered tool name and each result carries its effective
  `price` (`{currency, rules}`) and `sort_price` (USD per canonical call) so you can pick
  the cheapest entry (`admin_tools_search` returns the same fields).
- `tools/call` with `{"name": "<name>", "arguments": {...}}` runs the entry.
- `tools/list` lists `search_tool` first, then the 20 `admin_*` tools sorted by name,
  then every catalog tool ordered by `mcp_name`, paginated 100 per page with the cursor
  being the last tool name of the page (large dynamic catalogs such as monid's ~5,300
  endpoints are many pages — use `search_tool` to pick one). Catalogs are dynamic:
  plugins sync their provider's live list into a snapshot (D147); a new model or tool
  appears without a new plugin version.

**MCP Streamable HTTP header.** Every `POST /mcp` must send
`Accept: application/json, text/event-stream`. With only `application/json` or no
`Accept`, the server returns HTTP 406 `Not Acceptable: Client must accept both
application/json and text/event-stream`. The endpoint is POST only (`GET /mcp` → 405
`Allow: POST`, D204). `curl` example:

```sh
curl -sS http://127.0.0.1:8788/mcp \
  -H 'Content-Type: application/json' \
  -H 'Accept: application/json, text/event-stream' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"search_tool","arguments":{"query":"image"}}}'
```

**Tool names.** A plugin entry's declared `manifest.name` (for example
`hirebase_estimate`) is registered as a composite MCP name:

- local install `/abs/atomic_router_provider_hirebase.wasm` →
  `local_atomic_router_provider_hirebase__hirebase_estimate`
- GitHub install `github:org/repo:tag:asset.wasm` →
  `<org>_<repo>__<asset>__<declared name>`

Registered names are lowercase, chars outside `[a-z0-9_-]` become `_`, and names over 64
chars are truncated to 55 chars + `_` + 8 hex chars of sha256. `tools/list`, `search_tool`
and the chat `tools` merge return the **registered** name. `tools/call` (and
`/v1/images/generations`) resolves, in order: the exact (or normalized) registered name,
then a provider-qualified `<short>:<local_name>` (or `<plugin_key>:<local_name>`), where
`short` is the `local:<stem>` stem or the GitHub asset stem without `.wasm` and without
`atomic_router_provider_` — e.g. `fal:image_generate` resolves unambiguously — then the
declared plugin-local name (`hirebase_estimate`, `monid_run`, `arxiv_search`) when exactly
one installed entry has it. Ambiguous candidates are ranked priced/curated first
(cheapest first), and the error lists them plus a resolvable example; an unknown name
suggests the closest names and points at `search_tool`/`/v1/models` (D137, D201).

**Plugin skills.** Provider plugins bring their own skills at
`skill://<plugin-slug>/<skill>/SKILL.md`; the owner slug is `local_<wasm file stem>` for
a local install and `github_<org>_<repo>__<asset>` for a GitHub install. `skills/list`
shows the exact canonical URI.

**Media output on records.** Media invocations (`tools/call` on a media entry,
`/v1/images/generations`, media calls in the chat tool loop) store the returned URLs and
metadata (at most 8 items, URL ≤ 2,048 chars) as `media_output` on the request record;
`admin_records_get` returns it and the admin UI record detail previews images/video/audio.
Prompts and the rest of the provider response are not stored.

**Jobs workflow (D206–D208).** `jobs_find_companies` with `estimate: true` accepts
`limit: 0` and returns the total in `total_matches`; `jobs_match` scores the same job
text whether you pass role objects (which now carry `description`/`requirements`) or
`job_ids`, refetching a text-less object with `hirebase_get_job` ($0.005, noted in
`costs` and `refetched_job_ids`); `jobs_profile set` validates
`seniority`/`work_arrangement`/`salary_floor` and `links` is optional (14 required
fields); on a Free plan `jobs_profile ingest` parses a text resume locally
(`parsed_locally: true`) or returns an actionable `embed_failed` for a file;
`jobs_send_resume` validates recipients (`local@domain.tld`), returns the dry-run preview
as a normal `is_error: false` result with a `preview_hash` and a `no attachment` warning
when the attachment is null, and sends only with `confirm: true` plus that `preview_hash`
(bound to the exact content; a pending preview older than 30 minutes, a missing hash or
changed content is `invalid_request`, D229). See [`keys-needed.md`](./keys-needed.md).

## 6. Images and fal media entries

`POST /v1/images/generations` accepts the OpenAI Images shape
`{"model": "fal:image_generate", "prompt": "…", "n": 1, "size": "1024x1024", "response_format": "url"}`
and maps it onto the catalog media entry named by `model` (registered `mcp_name`,
provider-qualified `<short>:<local_name>` such as `fal:image_generate`, or a unique
declared name; one lazy catalog refresh on a miss). `image_generate` is declared by more
than one plugin (aimlapi + fal), so on a default install the qualified example resolves
unambiguously — an ambiguous name returns the priced-first candidates and a resolvable
example (D201):
`n` → `n`/`num_images` (whichever the entry schema declares, bounded by its schema
`maximum` when present; default 10 for `n` / 4 for `num_images`), `size` → `image_size`
`{width, height}`, `response_format` must be `url`. It returns
`{"created": <unix s>, "data": [{"url": "…"}]}` and records an `image` request (kind
`image`, wire format `openai_images`) with the same `media` attempt row and cost as a
`tools/call`. Unknown name → 404 `unknown_model`; a tool (non-media) entry or bad field →
400 `invalid_request`.

```sh
curl -sS http://127.0.0.1:8787/v1/images/generations \
  -H 'Content-Type: application/json' \
  -d '{"model":"fal:image_generate","prompt":"a red bicycle on a white background","size":"1024x1024"}'
```

The fal plugin (`crates/provider-fal`) is media-only: the eight curated `media` entries
below with static per-call price estimates, plus the full endpoint catalog synced from
`api.fal.ai/v1/models` (about 1,500 endpoints) as `fal_<endpoint>` media entries with
unknown price (`rules: []`), fal.ai pricing prose in the description when available, and
a `fal_schema` helper for per-endpoint input schemas. Settings `api_base_url` (default
`https://api.fal.ai`) and `fal_base_url` (default `https://fal.ai`) point the listing and
schema/pricing calls at overrides; hosts are `queue.fal.run`, `api.fal.ai`, `fal.ai`.
Effective `price` and `sort_price` are in `search_tool`, `admin_tools_search` and the
admin UI Tools page; operator overrides work like any entry. Unknown price means cost 0
from rules unless the plugin reports `measures.usd`; `sort_price` sentinel 1e30.

| fal entry | What it does | Estimate / call |
| --- | --- | --- |
| `image_generate` | Text → image (`fal-ai/flux/schnell`), `prompt`; `image_size`, `num_images` (1..4) | $0.003 (1 MP minimum) |
| `image_edit` | Text + `image_url` → edited image (`ideogram/v4.6/edit`) | $0.06 |
| `video_generate` | Text → video, polls the queue (`fal-ai/pixverse/v6/text-to-video`); on timeout call `video_get` with the id | $0.225 (5 s, 720p, no audio) |
| `video_get` | Free read of a queued video job by `id` | free |
| `audio_tts` | Text → speech (`heygen/heygen-voice/turbo`) | $0.004 (1,000 chars) |
| `audio_stt` | Audio URL → text (`fal-ai/cohere-transcribe`) | $0.004167 (60 s clip) |
| `upscale` | Image URL → upscaled image (`fal-ai/esrgan`) | $0.000575 |
| `background_remove` | Image URL → background removed (`fal-ai/imageutils/rembg`) | $0.000575 |

## 7. Plugins and keys

Every provider is one sandboxed WebAssembly component (`atomic-router:provider@0.2.0`)
carrying its connector, models, tools, media, skills, prices, settings, dependencies and
host allowlist; the eight shipped plugins install from GitHub ids in `[plugins] default`.
Set provider keys with `admin_settings_set` (or the admin UI Settings page / the install
`settings` map); setting a required key on a dynamic plugin wakes the catalog sync
immediately (`admin_plugins_refresh` / "Sync now" is the blocking sync-now path). A
dynamic plugin install returns after hook/describe with `synced_at = 0` and syncs in the
background (D216). Secrets stay in the local
SQLite database and are masked in admin responses; `reveal=true` returns plaintext only
over REST with the bearer, or over MCP with the admin bearer or `[mcp] reveal_secrets =
true`. Admin plugin routes — including `admin_plugins_refresh` and
`admin_plugins_remove` — accept a unique short reference (`fal`,
`atomic_router_provider_fal`) in place of the full id; ambiguous → 409 `conflict` with
`details.candidates`, unknown → 404 `not_found` with `details.candidates` (D203, D242,
D245). Full
mechanics, sync states, dependencies, backups/self-heal and how to write a plugin:
[`plugins.md`](./plugins.md). Keys each workflow needs:
[`keys-needed.md`](./keys-needed.md).

## 8. Admin UI and admin API

![atomic-router admin UI](./assets/admin-ui.png)

The binary embeds a SolidJS + Tailwind v4 SPA on the admin listener
(`http://127.0.0.1:8789/`), served next to the admin REST API. Every admin operation is a
page: overview (first-run **Get started** card when a plugin or key is missing), connect,
plugins (install, detail, refresh / "Sync now", missing-key and sync states, remove),
models and prices, tools and media search, settings (masked secrets, reveal), aliases
(with fallback/shadowing help), records and record detail with attempts and media
previews. Static assets need no token; sign in with the token from
`<managed_dir>/admin.token`. Unknown `/api/...` paths stay JSON 404/405 and are never
swallowed by the SPA fallback.

Twenty admin operations, available both as REST under `/api/v1/admin` (bearer token) and
as MCP `admin_*` tools (no admin token; any key unless `[mcp] require_token = true`, then
a configured data token) with the same JSON bodies and responses:
`admin_plugins_list`, `admin_plugins_get`, `admin_plugins_install`,
`admin_plugins_remove`, `admin_plugins_refresh`; `admin_settings_list`,
`admin_settings_set`; `admin_aliases_list`, `admin_aliases_set`, `admin_aliases_remove`;
`admin_models_list`, `admin_models_set_price`, `admin_models_reset_price`;
`admin_tools_list`, `admin_tools_search`, `admin_tools_set_price`,
`admin_tools_reset_price`; `admin_records_list`, `admin_records_get`;
`admin_connect_info` (`GET /api/v1/admin/connect`). Lists are `{"items": [...]}`; `SearchItem` carries
`price` and `sort_price`; `Record` carries `media_output` and `entry` (the plugin-local
tool name for `kind = "mcp_tool"` rows, `null` otherwise, D208); errors are
`{"error": {"code", "message", "details"?}}`. Admin REST requires
`Content-Type: application/json` only when the request has a body (an empty POST/PUT/DELETE
needs no header, D203); path ids may be percent-encoded (`/` as `%2F` in alias ids), and
plugin paths/`plugin_id?` accept short plugin references. `Plugin` records carry `dependencies`,
`missing_dependencies`, `catalog_ttl_s`, `synced_at`, `sync_error`, `missing_settings`,
`models_count`, `entries_count`; install resolves dependencies recursively and
`admin_plugins_remove` is 409 `conflict` with `details.dependents` unless `force=true`
(D148). A local plugin source that cannot be read or is not a wasm component is a 400
`invalid_request` (`details.field = "source"`).

**Anything that can reach `/mcp` can call all `admin_*` tools** — treat `/mcp` as admin
access; the bearer token only gates REST, and `[mcp] require_token = true` (with
`[auth] data_tokens`) requires a configured data token on every `/mcp` request (that token
still grants all 20 admin tools). `admin_settings_list` returns secret values
masked `"••••"` (`null` when unset); `reveal=true` returns plaintext only over REST, or
over MCP with the admin bearer on the request or `[mcp] reveal_secrets = true`.

**Health and metrics.** `GET /healthz` (`{"status":"ok"}`) and `GET /readyz`
(`{"status":"ready"}` / 503) work without a key on every listener; `GET /metrics`
(Prometheus text, aggregate counters, no secrets) is on the admin listener. Rotate the
admin token with `atomic-router rotate-admin-token` (the old token stops working
immediately); the token file is re-read on every admin request and fails closed — if it
is missing, unreadable or malformed admin REST returns 401 with a WARN until a valid
token is written (D222).

## 9. Records, costs and budgets

Every model or tool invocation is recorded: one `requests` row per operation plus
`request_attempts` rows per failover attempt, model round, tool run and nested
`call-plugin` call (the dependency's plugin id and cost). Records filter by model, alias,
plugin, kind and status, return filter-wide counts grouped by model/alias/plugin and
export CSV (`?format=csv` or `Accept: text/csv`, up to 10,000 rows). `Record.entry` is the
plugin-local tool name for `kind = "mcp_tool"` rows (`null` otherwise); the Records list
shows `entry ?? model` and record detail shows the estimated prompt breakdown — router
instruction / merged tools / client (`ceil(JSON chars / 4)`, not tokenizer counts). Chat
prompts and responses are not stored; media invocations store only their output
URLs/metadata (`media_output`).

Every model and tool has operator-editable prices (`admin_models_set_price`,
`admin_tools_set_price`, or the admin UI); `GET /v1/models?include=pricing` publishes
effective per-million-token rates. `[limits] budget_usd` + `budget_period`
(`day`/`month`/`total`, 0 = unlimited) returns 429 `budget_exceeded` before upstream
spend, after the model is validated; MCP catalog `tools/call` entries enforce the same
cap (tool error `code = budget_exceeded`; admin ops and `search_tool` are free, D215);
`/metrics` and `admin_records_list` expose remaining budget. Upstream error text stored
in `error_message` is sanitized (control characters/newlines → spaces, whitespace
collapsed, capped at 200 chars, D227) and may still carry provider-echoed content.
`budget_period = "total"` sums retained records only, so `[telemetry] retention_days`
bounds the total window (default 30 days). `[tools] merge = "matching"`
(default) merges only catalog entries whose name/tag words match whole request words
(3+ chars, stopwords dropped) and caps the merge at `merge_max = 32`; the count added is
returned in `X-Atomic-Router-Merged-Tools`; `all` merges every entry (also capped), `off`
adds none (D140, D147, D205). Opt-in hardening: `[auth] data_tokens`, `[mcp]
require_token`, `[limits] rate_limit_rpm`, `[cors] allowed_origins`, `[mcp]
allowed_hosts` — see [`self-hosting.md`](./self-hosting.md).

## 10. Architecture at a glance

Inside: **standardized APIs first**, and whatever has no spec is an **MCP tool**; a
**transparent pipe** (no policy rewriting, unknown top-level fields survive in
`extensions`, catalog tools merge into chat `tools`, the router instruction is prepended);
one **SQLite** store for plugins, settings, models, entries, skills, aliases, records and
the FTS5 index; one **Wasmtime** host with default-deny WASI, host allowlists, CPU budget
and memory limits. Provider keys never leave the machine except to the provider being
called.

Start here: [`architecture.md`](./architecture.md) · [`vision.md`](./vision.md) ·
[`spec/README.md`](../spec/README.md) · [`spec/provider-contract.md`](../spec/provider-contract.md) ·
[`spec/data-shapes.md`](../spec/data-shapes.md) · [`spec/security.md`](../spec/security.md) ·
[`decisions.md`](./decisions.md) (the ADR log).

## 11. Built for agents

- Every chat request carries the injected router instruction, and the MCP server
  advertises `instructions` plus the four bundled skills (`skill://router/<name>/SKILL.md`)
  plus plugin-bundled skills, so a connected agent can discover the router on its own.
- `skills/list` shows canonical `skill://<owner>/<skill>/SKILL.md` URIs;
  `skill://<skill>/SKILL.md` also resolves when one owner has that skill, and `tools/call`
  accepts the registered `mcp_name`, a provider-qualified `<short>:<local_name>` or an
  unambiguous declared tool name (D137, D201).
- [`llms.txt`](../llms.txt) is a compact index of the repository docs; [`AGENTS.md`](../AGENTS.md)
  carries the rules for coding agents in this repo.

## 12. Caveats and risks

Read `skill://router/atomic-router-security/SKILL.md` before sending email or uploading a
resume, and [`spec/security.md`](../spec/security.md) for the threat model. In brief:

- **Any-key loopback.** Data and MCP accept any key or none; anything that can reach
  `/mcp` can call all 20 admin tools (read settings masked, or plaintext with the admin
  bearer / `reveal_secrets`, and change configuration). A LAN MCP bind exposes them to
  the network. Bind loopback (default), or set `[auth] data_tokens`, `[mcp]
  require_token = true`, `[mcp] allowed_hosts`, `[limits] rate_limit_rpm` and
  `[cors] allowed_origins` when exposing the router; `[system_prompt] mcp_url` should
  name the LAN URL on a wildcard bind.
- **Secrets and private state at rest.** Provider keys live unencrypted in
  `~/.atomic-router/router.sqlite3`; the whole managed tree is private (0700 dirs, 0600
  files): `router.sqlite3` + `-wal`/`-shm`, `admin.token`, `config.toml` (it can hold
  `[auth] data_tokens`), `run.json`, `module.wasm`, plugin `/data` files (jobs PII),
  `logs/` files. Rotate the admin token with `atomic-router rotate-admin-token`.
- **Backups.** The backup set is `router.sqlite3` (SQLite `.backup`), `admin.token`,
  `config.toml` and `plugins/` including `data/` — keep it 0600 in a 0700 directory;
  restore while stopped. A database-only restore self-heals missing plugin modules from
  their recorded source id (network needed for GitHub ids). See
  [`self-hosting.md#backup-and-restore`](./self-hosting.md#backup-and-restore).
- **Plugins are unsigned.** The trust anchor is the GitHub tag you install; sha256 is
  recorded and shown. Plugins run sandboxed (default-deny WASI, one `/data` preopen,
  host allowlist — exact hosts, any port when no port is given, checked for both
  `http-fetch` and `ws-connect` — a bare `host[:port]` entry matches any scheme and any
  port unless one is given, and `https://`/`http://`/`ws://`/`wss://` entries require that
  scheme, D225; response bodies capped at 64 MiB while streaming, stream channels hold 64
  chunks, nested streams cap at 64 MiB, guest logs 8 KiB, `cpu_budget_ms` cumulative per
  invocation, 256 MiB linear memory with table/instance limits, deadlines, D223/D224); a
  combo plugin inherits its dependencies' trust (D148) and key-form cross-repo
  dependencies resolve via `/releases/latest`. GitHub asset fetches are size-capped while
  streaming (D228).
- **What leaves the machine.** Prompts, inputs and images go to the provider whose plugin
  serves the request (aimlapi, openrouter, fal, monid, hirebase, atomic-mail, jev).
  Dynamic catalogs fetch model/tool lists from the provider (fal and openrouter listing
  endpoints are unauthenticated). Sending mail is an external side effect — confirm
  recipient, subject, body and attachment first (`jobs` requires `confirm: true` with
  the preview's `preview_hash`, valid for 30 minutes, D229).
- **Upstream errors.** An upstream 401/error passes through as `provider_error` with
  `X-Atomic-Router-Provider: <plugin_id>` on data-plane responses and `details.provider`
  in admin/MCP error JSON (D203); stored error text is sanitized and capped at 200 chars
  but may still contain provider-echoed content (D227).
- **Spend.** Set `[limits] budget_usd` + `budget_period`; the cap covers both the data
  plane and MCP catalog `tools/call` entries (D215); unknown price (`rules: []`) costs 0
  unless the plugin reports `measures.usd`; media entries may hold static estimates only. `budget_period = "total"` counts retained records only
  (`retention_days`).
- **Prompt size.** Large dynamic catalogs are bounded by `[tools] merge = "matching"`
  (whole words, stopwords dropped) and `merge_max = 32`; `all` without `merge_max` can
  flood chat prompts. `X-Atomic-Router-Merged-Tools` reports the count added.
- **Install caveat.** `curl … | sh` runs a remote script; pin `ATOMIC_ROUTER_VERSION` or
  read `install.sh` first. It verifies the release `SHA256SUMS` and fails closed.
- **Local scale, no TLS.** One developer's machine, one SQLite file, 64 instances (16 GiB
  ceiling), 16 realtime sessions, 30-day record retention by default. Terminate TLS in a
  reverse proxy; see [`self-hosting.md`](./self-hosting.md).
