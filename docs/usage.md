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
| MCP plane | `http://127.0.0.1:8788/mcp` | Streamable HTTP MCP (revision 2026-07-28, POST only — `GET /mcp` is 405 `Allow: POST`): catalog tools and media, `search_tool`, the 40 `admin_*` tools, skills, `instructions`; `/healthz`, `/readyz` |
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
grants all 40 admin tools) is required.

**Where to get the exact URLs and snippets.**

- Admin UI → **Connect** page (`/connect`): bound data/MCP/admin/UI URLs with copy
  buttons, the client key card (separate `Data plane` and `MCP` badges: `any key accepted`
  or the required token count, and `MCP: data token required` only when `[mcp]
  require_token = true`), one tab per client (`?client=<slug>` deep links: Claude Code,
  Codex, Cursor, OpenCode, Hermes, Pi, Freehand, OpenAI SDK, MCP client), the admin token
  path with a `cat <path>` command, and the bundled skill URIs. The Freehand/Codex/
  OpenCode/Hermes/Pi samples pick a chat model from a plugin with all required settings
  configured and otherwise show `<chat-model>` (set a provider key first).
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
  snippets); `admin_connect_info` (D190, D211). No secret values are ever returned.

**Point an agent at the router — nothing router-specific is required of it.** Substituting
a provider key for `atomic-router-local` (or for `<your data_token>` in required mode) is
all a client needs; each section below matches a Connect tab.

### Claude Code

Anthropic Messages on the data plane:

```sh
ANTHROPIC_BASE_URL=http://127.0.0.1:8787 ANTHROPIC_AUTH_TOKEN=atomic-router-local claude
```

Add the router's MCP tools to Claude Code:

```sh
claude mcp add --transport http atomic-router http://127.0.0.1:8788/mcp \
  --header "Authorization: Bearer atomic-router-local"
```

### Codex

`~/.codex/config.toml` — OpenAI Responses through the router, plus the optional MCP
server:

```toml
# put this key in the environment Codex starts from:
# export ATOMIC_ROUTER_API_KEY=atomic-router-local
model = "<chat-model>"
model_provider = "atomic-router"

[model_providers.atomic-router]
name = "atomic-router"
base_url = "http://127.0.0.1:8787/v1"
env_key = "ATOMIC_ROUTER_API_KEY"
wire_api = "responses"
stream_idle_timeout_ms = 2700000

# optional: router MCP tools
[mcp_servers.atomic-router]
url = "http://127.0.0.1:8788/mcp"
bearer_token_env_var = "ATOMIC_ROUTER_API_KEY"
```

### Cursor

Settings → Models (OpenAI-compatible override): base URL `http://127.0.0.1:8787/v1`, API
key `atomic-router-local`. For the MCP server, `~/.cursor/mcp.json`:

```json
{
  "mcpServers": {
    "atomic-router": {
      "url": "http://127.0.0.1:8788/mcp",
      "headers": { "Authorization": "Bearer atomic-router-local" }
    }
  }
}
```

### OpenCode

`~/.config/opencode/opencode.json` (or a project `opencode.json`):

```json
{
  "$schema": "https://opencode.ai/config.json",
  "provider": {
    "atomic-router": {
      "npm": "@ai-sdk/openai-compatible",
      "name": "atomic-router",
      "options": { "baseURL": "http://127.0.0.1:8787/v1", "apiKey": "atomic-router-local" },
      "models": { "<chat-model>": { "name": "<chat-model>" } }
    }
  }
}
```

### Hermes

Interactive prompt (saved to `~/.hermes/config.yaml`):

```sh
hermes model   # choose "Custom endpoint", then enter:
#   base URL: http://127.0.0.1:8787/v1
#   model:    <chat-model>
#   API key:  atomic-router-local
```

### Pi

`~/.pi/agent/models.json` (then `/model` reloads the file):

```json
{
  "$schema": "https://pi.dev/schemas/models.schema.json",
  "providers": {
    "atomic-router": {
      "baseUrl": "http://127.0.0.1:8787/v1",
      "api": "openai-completions",
      "apiKey": "atomic-router-local",
      "models": [{ "id": "<chat-model>" }]
    }
  }
}
```

### Freehand

One session through the router (no config edit), then register the MCP tools:

```sh
export ATOMIC_ROUTER_API_KEY=atomic-router-local
freehand --provider openai-chat --api-base http://127.0.0.1:8787 --api-key-env ATOMIC_ROUTER_API_KEY --model "<chat-model>" -p "Say hi"
freehand mcp add atomic-router --url http://127.0.0.1:8788/mcp --header "Authorization=Bearer atomic-router-local"
```

Or merge the connection and MCP server into `~/.freehand/config.json`
(`connections.atomic-router.config` with `provider: "openai-chat"`, `api_base:
"http://127.0.0.1:8787"`, `auth: "api_key"`, `api_key_env: "ATOMIC_ROUTER_API_KEY"`,
`model: "<chat-model>"`, plus `mcp_servers.atomic-router` with `url` and the
`Authorization` header).

### OpenAI SDK

Base URL `http://127.0.0.1:8787/v1`, any API key (or a configured `[auth] data_tokens`
value); both wire formats work — OpenAI Chat Completions (`/v1/chat/completions`) and
OpenAI Responses (`/v1/responses`):

```python
from openai import OpenAI
client = OpenAI(base_url="http://127.0.0.1:8787/v1", api_key="atomic-router-local")
client.chat.completions.create(model="<model>", messages=[{"role": "user", "content": "Say hi"}], max_tokens=16)
```

Raise the SDK client timeout for long streams (see §13).

### Generic MCP

Add `http://127.0.0.1:8788/mcp` as a Streamable HTTP MCP server (any key or none, or a
configured data token when `[mcp] require_token = true`). Raw HTTP clients must send
`Accept: application/json, text/event-stream` on every `POST /mcp`; without both media
types the server answers HTTP 406 `Not Acceptable: Client must accept both
application/json and text/event-stream`. The endpoint is stateless POST only: `GET /mcp`
(and `GET /mcp/`) answers 405 with `Allow: POST` and a JSON-RPC `-32601` message. Protocol
negotiation follows rmcp/SEP-2567: `initialize` echoes `2025-11-25` when offered and
answers `2025-11-25` when a client offers `2026-07-28` (that revision has no `initialize`;
send `MCP-Protocol-Version: 2026-07-28` plus the `Mcp-Method`/`Mcp-Name` headers and
`params._meta` instead).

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
`search_tool` (a fal-only install returns `[]`). **3D generation is a media entry**
(D278): the aimlapi plugin declares `mesh_generate` (tags `3d`, `media`; 30-minute entry
timeout) taking a `model` plus `prompt` and/or `image_url`/`front_image_url`, returning
JSON with the GLB URL (and a `resource` block); there is no `/v1/3d/generations` route
yet (Q88).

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
errors tell you to set the key in the admin UI (Plugins → <plugin> → Settings) or
`admin_settings_set` (REST `PUT /api/v1/admin/settings/<plugin_id>/<name>`). **Actionable
errors (D264):** admin REST and MCP tool-error envelopes put `details.hint` (the fix),
`details.example` (a corrected value, when one exists) and `details.docs` (a docs URL)
inside the existing `details` object — install sources, bad settings, aliases, models,
records and admin requests carry them; data-plane envelopes (OpenAI, Anthropic, Decisions)
carry no `details`, so the guidance is inline in `message` (e.g. a missing setting names
the setting).

## 4. Fallback, aliases and failover

- **Same-name chain.** Every provider that declares the same model name joins one
  fallback chain for that `(surface, model)` sorted by `sort_price` (cheapest first;
  ties by plugin id, then declared name). A plugin instance is keyed by its source id —
  reinstalling the same key with a new `api_key` replaces the old key (settings not named
  in the install map are kept); two keys for one provider need two local `.wasm` copies
  with distinct file names, whose same-name models join the chain and whose `plugin_id`
  appears on every attempt record (D141).
- **Commit points** (D248): **wire commit** = response headers sent; **content commit** =
  the first real content/state frame queued. Failover is allowed until the content commit
  (a keepalive is wire bytes, not content): any error, timeout, trap, missing setting,
  connect failure or an in-band provider stream error event before it moves to the next
  target (D56, D188). After the content commit an error is in-protocol and does not fail
  over; after the wire commit (headers sent) a pre-content failure is an in-protocol SSE
  error frame on HTTP 200, never followed by `[DONE]`. Chain exhausted before headers →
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
- `tools/list` lists `search_tool` first, then the 40 `admin_*` tools sorted by name,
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
`atomic_router_provider_` — e.g. `fal:fal_fal-ai_flux_schnell` resolves unambiguously — then the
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
`{"model": "fal_fal-ai_flux_schnell", "prompt": "…", "n": 1, "size": "1024x1024", "response_format": "url"}`
and maps it onto the catalog media entry named by `model` (registered `mcp_name`,
provider-qualified `<short>:<local_name>` such as `fal_fal-ai_flux_schnell`, or a unique
declared name; one lazy catalog refresh on a miss). Per-model entries (`fal_fal-ai_flux_schnell`, `aimlapi_image_generate_flux_schnell`, …) are
plugin-local; an ambiguous name returns the priced-first candidates and a resolvable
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
  -d '{"model":"fal_fal-ai_flux_schnell","prompt":"a red bicycle on a white background","size":"1024x1024"}'
```

The fal plugin (`aimlapi/atomic-router-plugins` `crates/provider-fal`) exposes the full
endpoint catalog synced from `api.fal.ai/v1/models`: 1,497 per-model entries named
`fal_<slug(endpoint_id)>` (e.g. `fal_fal-ai_flux_schnell`; 62 `tool`, 1,435 `media`; they
are entries, 0 `Model` rows), each with a compacted input schema (1,465 own schemas; 32
fall back to a generic schema tagged `schema_unavailable`), per-entry `timeout_ms` by
category (60 s tool, 120 s speech/realtime, 180 s image/text/audio, 300 s
3D/audio-to-video, 900 s video) and a listed unit price + `usd 1/1` (1,447 priced, 50
unpriced with empty rules; the old 7 curated generative entries are retired, `fal_schema`
is kept; `video_get` is superseded by `fal_request_get`). Helpers: `fal_schema` (free,
fetch a model's Queue OpenAPI input schema) and `fal_request_get` (free read of a queued
job by `request_id`). Entries poll the queue inside `timeout_ms − 30 s`; a 504 carries
`request_id`/`status_url`/`response_url`. Settings `api_base_url` (default
`https://api.fal.ai`) and `fal_base_url` (default `https://fal.ai`) point the listing and
schema/pricing calls at overrides; hosts are `queue.fal.run`, `api.fal.ai`, `fal.ai`.
Effective `price` and `sort_price` are in `search_tool`, `admin_tools_search` and the
admin UI Tools page; operator overrides work like any entry. Unknown price means cost 0
from rules unless the plugin reports `measures.usd`; `sort_price` sentinel 1e30.

## 7. Plugins and keys

Every provider is served by one sandboxed WebAssembly plugin (provider module)
(`atomic-router:provider@0.4.0`) carrying its connector, models, tools, media, skills,
prices, settings, dependencies and host allowlist. One plugin (`aimlapi`) lives in this
repository and installs from the GitHub id in `[plugins] default`; the other seven
(`openrouter`, `fal`, `monid`, `hirebase`, `atomic-mail-agentic`, `jev`, `jobs`) live in
the default plugin registry `github:aimlapi/atomic-router-plugins`
and are installed on demand through `registry:<id>` or the Admin UI Discover tab —
see [`plugins.md`](./plugins.md) and [`registry.md`](./registry.md).

**Install sources (D263):** `https://github.com/<o>/<r>/releases/download/<tag>/<asset>`
(primary), `file:/abs/path.wasm` (primary local), aliases `github:<o>/<r>:<tag>:<asset>`
and `/abs/path.wasm`, `…/releases/latest/download/<asset>` (resolved and pinned at
install), and `registry:<id>` / `registry:<o>/<r>:<id>`; tags are exact. Every source
error carries `details.hint`, `details.example` and `details.docs` (D264).

Set provider keys with `admin_settings_set` (or the admin UI **Plugins → <plugin> →
Settings** / the install `settings` map); setting a required key on a dynamic plugin wakes
the catalog sync immediately (`admin_plugins_refresh` / "Sync now" is the blocking
sync-now path). A dynamic plugin install returns after hook/describe with `synced_at = 0`
and syncs in the background (D216). Setting kinds are `string`, `secret`, `bool`,
`number`, `url` and `oauth` — an `oauth` setting has no operator value; connect the
account instead (§17). Secrets stay in the local SQLite database and are masked in admin
responses; `reveal=true` returns plaintext only over REST with the bearer, or over MCP
with the admin bearer or `[mcp] reveal_secrets = true`. Admin plugin routes — including
`admin_plugins_refresh` and `admin_plugins_remove` — accept a unique short reference
(`fal`, `atomic_router_provider_fal`) in place of the full id; ambiguous → 409 `conflict`
with `details.candidates`, unknown → 404 `not_found` with `details.candidates` (D203,
D242, D245). Full mechanics, sync states, dependencies, registries, OAuth, backups/
self-heal and how to write a plugin: [`plugins.md`](./plugins.md) and
[`registry.md`](./registry.md). Keys each workflow needs: [`keys-needed.md`](./keys-needed.md).

## 8. Admin UI and admin API

![atomic-router admin UI](./assets/admin-ui.png)

The binary embeds a SolidJS + Tailwind v4 SPA on the admin listener
(`http://127.0.0.1:8789/`), served next to the admin REST API. The sidebar groups pages as
**Overview** · **SET UP** (Connect, Plugins, Models, Tools & media, Aliases) · **OBSERVE**
(Records, Analytics) · **ROUTER** (Settings, Docs ↗). Settings is **instance-only**:
update (current version, Last checked, Check now, plugins update line), read-only access &
auth info and docs links — plugin settings live on **Plugins → <plugin> → Settings**
(the `?tab=settings` deep link; OAuth settings render a Connect/Disconnect control, §17).
The Connect page has one tab per client with `?client=<slug>` deep links (Claude Code,
Codex, Cursor, OpenCode, Hermes, Pi, Freehand, OpenAI SDK, MCP client), the client key
card and the MCP-is-admin warning. The Plugins page adds a Discover tab (registry
browser: install / update / reinstall / replace, registry selector, Add repository),
update badges and **Update all** / **Check for updates**. Every popover/select/tooltip
portals to `document.body` with fixed positioning (layer order: tooltip 9000 < dialog
10000 < popover/select 10100 < toast 11000). Docs links point at
`https://github.com/aimlapi/atomic-router/blob/main/docs/<file>.md#<anchor>` (guarded by
`ui/src/lib/docs.test.ts`). An update banner appears on every page when a router release
is known. Any committed `ui/dist` file (e.g. `/fonts/*`, the Inter OFL notice) is served
by its relative path before the `index.html` fallback. Static assets need no token; sign
in with the token from `<managed_dir>/admin.token`. Unknown `/api/...` paths stay JSON
404/405 and are never swallowed by the SPA fallback.

**Forty** admin operations, available both as REST under `/api/v1/admin` (bearer
token) and as MCP `admin_*` tools (no admin token; any key unless `[mcp] require_token =
true`, then a configured data token) with the same JSON bodies and responses:
`admin_plugins_list`, `admin_plugins_get`, `admin_plugins_install`,
`admin_plugins_remove`, `admin_plugins_refresh`; `admin_settings_list`,
`admin_settings_set`; `admin_aliases_list`, `admin_aliases_set`, `admin_aliases_remove`;
`admin_models_list`, `admin_models_set_price`, `admin_models_reset_price`;
`admin_tools_list`, `admin_tools_search`, `admin_tools_set_price`,
`admin_tools_reset_price` (`admin_tools_list` is paged/summarised: `limit` 1..=500
(default 100), `cursor` (keyset `mcp_name`, or the numeric offset when `q` is set),
`fields=summary|full`, `q` (FTS, paged with the real match count), `kind=tool|media`,
`plugin=<plugin id/key/short ref>`, `price_source=plugin|operator`, `name=<exact mcp_name>`
→ `{items, next_cursor, total}`; `admin_models_list` returns
all models (the Models page slices 100 rows client-side); `admin_plugins_get` takes
`descriptor=full|summary|none`; D299);
`admin_records_list`, `admin_records_get`;
`admin_connect_info` (`GET /api/v1/admin/connect`); `admin_update_info`,
`admin_update_check`, `admin_update_apply`, `admin_update_ignore` (§14);
`admin_analytics_query` (`GET /api/v1/admin/analytics`, §15);
`admin_plugins_updates`, `admin_plugins_updates_check`, `admin_plugins_update`,
`admin_plugins_update_all` (§14 Plugin updates);
`admin_registries_list`, `admin_registries_get`, `admin_registries_add`,
`admin_registries_remove`, `admin_registries_sync`, `admin_registries_plugins`
([`registry.md`](./registry.md#admin-ops));
`admin_plugin_oauth_start`, `admin_plugin_oauth_status`, `admin_plugin_oauth_complete`,
`admin_plugin_oauth_disconnect`, `admin_plugin_oauth_cancel` (§17, D336). Anonymous usage telemetry is design-only in v0.7.3
(no `admin_telemetry_*` ops; §16, D255). Lists are `{"items": [...]}`; `SearchItem`
carries `price` and `sort_price`; `Record` carries `media_output` and `entry` (the
plugin-local tool name for `kind = "mcp_tool"` rows, `null` otherwise, D208); errors are
`{"error": {"code", "message", "details"?}}`. Admin REST requires
`Content-Type: application/json` only when the request has a body (an empty POST/PUT/DELETE
needs no header, D203); path ids may be percent-encoded (`/` as `%2F` in alias ids), and
plugin paths/`plugin_id?` accept short plugin references. `Plugin` records carry
`dependencies`, `missing_dependencies`, `catalog_ttl_s`, `synced_at`, `sync_error`,
`missing_settings`, `models_count`, `entries_count` and `update` (`PluginUpdate | null`,
§14); install resolves dependencies recursively and `admin_plugins_remove` is 409
`conflict` with `details.dependents` unless `force=true` (D148). A local plugin source
that cannot be read or is not a wasm component is a 400 `invalid_request` (`details.field
= "source"`), and every install-source failure adds `details.hint`, `details.example` and
`details.docs` (D263, D264).

**Anything that can reach `/mcp` can call all `admin_*` tools** — treat `/mcp` as admin
access; the bearer token only gates REST, and `[mcp] require_token = true` (with
`[auth] data_tokens`) requires a configured data token on every `/mcp` request (that token
still grants all 40 admin tools). `admin_settings_list` returns secret values
masked `"••••"` (`null` when unset); `reveal=true` returns plaintext only over REST, or
over MCP with the admin bearer on the request or `[mcp] reveal_secrets = true`.

**Health and metrics.** `GET /healthz` (`{"status":"ok"}`) and `GET /readyz`
(`{"status":"ready"}` / 503) work without a key on every listener; `GET /metrics`
(Prometheus text, aggregate counters, no secrets) is on the admin listener (also the
plugin cache/compile/precompiled/pool gauges, §13). Rotate the admin token with
`atomic-router rotate-admin-token` (the old token stops working immediately); the token
file is re-read on every admin request and fails closed — if it is missing, unreadable or
malformed admin REST returns 401 with a WARN until a valid token is written (D222).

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
effective per-million-token rates. When the effective price has a `usd` rule and an
attempt reports `measures.usd` (even 0), only the `usd` rule is billed (`usd × rate /
per`; no `calls` + `usd` double count, D294); otherwise cost is Σ over all matching
rules. `sort_price` for tool/media rows uses `calls` rules first, else a `usd` rule's
`rate / per` (1e30 sentinel when neither matches). `[limits] budget_usd` + `budget_period`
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
[`decisions.md`](./decisions.md) (the generated ADR index; entries in [`decisions/`](./decisions/)).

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
  `/mcp` can call all 40 admin tools (read settings masked, or plaintext with the admin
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
- **Plugins are unsigned; registry installs verify sha256.** The trust anchor is the
  GitHub tag (or registry) you install: registry entries pin the asset's `sha256` (and
  optional `size_bytes`) and the router verifies it before install, while direct GitHub
  installs record and show the sha256 (no minisign signature in v1, Q89). Registries are
  trusted by GitHub owner (`github:aimlapi/atomic-router-plugins` is the default). Plugins
  run sandboxed (default-deny WASI, one `/data` preopen,
  host allowlist — exact hosts, any port when no port is given, checked for both
  `http-fetch` and `ws-connect` — a bare `host[:port]` entry matches any scheme and any
  port unless one is given, and `https://`/`http://`/`ws://`/`wss://` entries require that
  scheme, D225; response bodies capped at 64 MiB while streaming, stream channels hold 64
  chunks, nested streams cap at 64 MiB, guest logs 8 KiB, `cpu_budget_ms` cumulative per
  invocation (120 s; D297), 512 MiB linear memory with table/instance limits, deadlines,
  D223/D224, D297); a
  combo plugin inherits its dependencies' trust (D148) and key-form cross-repo
  dependencies resolve via `/releases/latest`. GitHub asset fetches are size-capped while
  streaming (D228).
- **What leaves the machine.** Prompts, inputs and images go to the provider whose plugin
  serves the request (aimlapi, openrouter, fal, monid, hirebase, atomic-mail-agentic,
  jev).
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

## 13. Streaming keepalive and timeouts

A streaming chat request (`/v1/chat/completions`, `/v1/responses`, `/v1/messages` with
`stream: true`) gets its `200` and SSE headers immediately, and the router writes a
keepalive frame while the upstream is silent — every `keepalive_ms` (15 s by default),
between deltas and between tool rounds, never after the terminal frame:

| wire format | keepalive frame |
| --- | --- |
| OpenAI Chat Completions | `: keepalive` (SSE comment) |
| OpenAI Responses | `event: keepalive` / `data: {"type":"keepalive"}` |
| Anthropic Messages | `event: ping` / `data: {"type":"ping"}` |

Keepalives are not content: they do not reset the deadlines and they do not commit the
stream (failover is still possible until the first real frame). A pre-content failure
after the headers went out is an in-stream error event on HTTP 200 and is never followed
by `[DONE]`; before the headers it is the normal HTTP error envelope (504 `timeout`
when the deadline expired). Responses carry
`Cache-Control: no-cache` and `X-Accel-Buffering: no` (no `Content-Length`), so reverse
proxies forward the bytes.

**Router defaults** (`[timeouts]`, ms unless `_s`; `0` disables a deadline; the ceiling is
30 days):

| key | default | scope |
| --- | --- | --- |
| `keepalive_ms` | 15000 | streaming keepalive cadence (`0` = off; `0` or `1000..=300000`) |
| `first_event_ms` | 2700000 (45 min) | streaming attempt: invoke start → first content/state frame (keepalives and upstream pings do not count) |
| `idle_ms` | 2700000 (45 min) | after content commit: max gap between content/state frames |
| `nonstream_ms` | 1200000 (20 min) | `stream: false` attempt, all three formats (15 min work + 5 min margin) |
| `total_ms` | 0 (unlimited) | whole logical request (rounds, attempts, tool time) when > 0 |
| `tool_run_ms` / `media_ms` | 60000 / 300000 | global opaque tool / media attempt; a descriptor entry `timeout_ms` overrides |
| `connect_ms` | 10000 | upstream `http-fetch` connect timeout |
| `decision_ms` / `embedding_ms` / `audio_ms` | 30000 / 30000 / 300000 | complete-only surfaces |
| `realtime_idle_s` / `realtime_max_s` | 300 / 3600 | realtime session |
| `describe_ms` / `install_ms` / `sync_ms` | 30000 / 30000 / 2700000 (45 min) | plugin lifecycle; the CPU tick budget for describe/sync is `max(cpu_budget_ms, deadline)` (D297) |
| `registry_sync_ms` | 15000 | one plugin registry index fetch (`1000..=120000`; §14 Plugin updates) |
| `allow_request_override` | false | opt-in per-request timeout headers |

**Per-entry timeout.** A provider descriptor may declare `timeout_ms` on a model or on a
tool/media entry (e.g. a batch tool that runs for days: `604800000`; a 3D render:
`86400000`); `0` means no deadline for that entry. It replaces the global attempt deadline
for that entry (capped by `total_ms` when set and by 30 days).

**Per-request overrides** are opt-in: with `[timeouts] allow_request_override = true` a
request may send any of `x-atomic-router-timeout-ms`, `x-atomic-router-first-event-ms`,
`x-atomic-router-idle-ms` and `x-atomic-router-keepalive-ms`. A nonzero value is clamped
to its ceiling — `x-atomic-router-timeout-ms` to `min(header, total_ms)` when `total_ms > 0`
(else 30 days), `first-event`/`idle` to `min(30 days, config value when > 0)`, `keepalive` to
`min(1000..=300000, config keepalive_ms when > 0)`; `0` disables that deadline for the
request (all four headers); malformed values are ignored.

**Client-side timeouts are not the router's.** A 15-minute non-streaming call or a
45-minute silent stream still has to survive the client's own timer — raise it:

- **OpenAI Python SDK**: `timeout` defaults to 600 s — pass `timeout=1_000_000` (or
  `timeout=httpx.Timeout(1_000_000, read=2_700_000)` for long streams).
- **OpenAI Node SDK**: `timeout` option; Node `fetch`/undici also times out headers and
  body at 300 s — use a custom `Agent({ headersTimeout, bodyTimeout })` (or undici
  `Client` options) above 2 700 000 ms.
- **Anthropic Python SDK**: `timeout` (default 600 s) and the streaming read timeout
  (default 300 s) — raise both.
- **Anthropic TypeScript SDK**: `timeout` and `streamIdleTimeout` (default 300 s; set to
  `null` or ≥ 2 700 000).
- **Codex CLI**: `stream_idle_timeout_ms` (default 300 000) → ≥ 2 700 000; the Responses
  keepalive events reset it.
- **Claude Code**: `CLAUDE_STREAM_IDLE_TIMEOUT_MS` ≥ 2 700 000 (its event-level watchdog
  still ends a pings-only stream at about 12.5 min at 300 s defaults) and/or
  `CLAUDE_ENABLE_STREAM_WATCHDOG=0`.
- **Vercel AI SDK**: `firstChunkMs` / `chunkMs` timers ignore comments — raise them or
  leave them unset.
- nginx `proxy_read_timeout` 60 s, AWS ALB 60 s, Cloudflare 125 s are fine with the 15 s
  keepalive; keep proxy buffering off (`X-Accel-Buffering: no` is sent).

Timeouts surface as `timeout` 504 with `details.deadline` in the admin/MCP error JSON
(`first_event_ms`, `nonstream_ms`, `idle_ms`, `total_ms`, `tool_run_ms`, `media_ms`,
`decision_ms`, `audio_ms`, `embedding_ms`, `realtime_idle_s`, `realtime_max_s`, plus
`analytics_query_ms` for the analytics query); after headers a pre-content failure is an
in-stream SSE error event on HTTP 200, and after the content commit `idle_ms` / `total_ms`
expiry is an in-stream error event with code `timeout`.

**Runtime scale (D267–D269).** `[limits]` bounds the in-memory plugin caches:
`wasm_bytes_cache_mib` (128, LRU bytes of `module.wasm`), `component_cache_max` (128,
compiled components) and `component_cache_bytes_mib` (256, compiled `size_bytes`); `0` =
unlimited. `precompiled_cache = true` keeps Wasmtime's on-disk compiled cache under
`<managed_dir>/cache/wasmtime` with soft limit `precompiled_cache_mib = 512` MiB (`0` =
disabled). Boot is lazy: readiness trusts each plugin's persisted descriptor snapshot
(`descriptor_json` + hash, same module sha256, same contract) and compiles nothing; plugins
whose snapshot is missing/stale are described by a background sweep
(`descriptor_sweep_interval_s = 300`, `0` = off) with concurrency
`catalog_sync_concurrency = 4`. `GET /metrics` exposes the cache/compile/precompiled gauges
(`atomic_router_wasm_cache_*`, `atomic_router_component_cache_*`,
`atomic_router_component_evictions_total, atomic_router_component_compiles_total, atomic_router_precompiled_cache_hits_total, atomic_router_precompiled_cache_misses_total, atomic_router_pool_instances_live`) and `wasm_pooling = false` keeps the on-demand allocator
unless the scale benchmark justifies pooling.

## 14. Updates

The router checks its GitHub releases once a day (`[update] repo`, default
`aimlapi/atomic-router`, channel `stable`; `prerelease` uses the releases API with an
ETag). When a newer tag exists it downloads the asset for this platform, verifies it —
Ed25519 minisign signature over `SHA256SUMS` with the built-in public key and the trusted
comment `atomic-router <tag>`, SHA-256 of the asset, then `atomic-router --version` —
and stages it under `~/.atomic-router/updates/<version>/`. Nothing is applied without a
click or a call.

- **Admin UI**: an update banner appears on every page — downloading with progress, then
  **Restart & update** (with a Release notes link, **Later**, and **Skip this version**),
  then "Restarting…" polling until the new version answers. Settings shows the current
  version, **Last checked** and **Check now**.
- **Admin API / MCP**: `GET /api/v1/admin/update` (`admin_update_info`) returns the state
  (`current_version`, `status`, `latest`, `staged`, `download`, `ignored_version`,
  `last_error`, …); `POST /api/v1/admin/update/check` (`admin_update_check`) checks now
  and auto-downloads; `POST /api/v1/admin/update/apply` (`admin_update_apply`) returns 202
  `{status:"applying", from_version, to_version, restart, restart_in_ms:300}` and schedules
  the restart (with `[update] enabled = false` it is 409 `conflict`
  `details.reason = "update_disabled"`); `POST /api/v1/admin/update/ignore`
  (`admin_update_ignore`) with `{"version":"0.5.0"}` skips that version, and
  `{"version":null}` clears `ignored_version`.

```sh
TOKEN=$(cat ~/.atomic-router/admin.token)
curl -sS -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8789/api/v1/admin/update | jq .
curl -sS -X POST -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8789/api/v1/admin/update/check | jq .
curl -sS -X POST -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8789/api/v1/admin/update/apply | jq .
```

- **Agents**: the MCP server adds one sentence to `instructions` naming
  `admin_update_info`; while an update is known, every successful `tools/call` carries
  `_meta["io.atomic-router/update"] = {"available", "version", "staged"}` and the
  `search_tool` / `admin_connect_info` JSON gains an `"update"` object
  (`available`, `current_version`, `version`, `staged`, `release_url`, `admin_url`).
  Agents should offer the update; the Admin UI button is the primary way to apply.
- **Restart behaviour**: apply answers 202 and restarts ~300 ms later after draining
  in-flight requests for up to `[update] drain_timeout_s` (10 s). Under a login service
  the process exits 75 and launchd/systemd starts the new binary; in the foreground it
  `execv`s itself with the same arguments. The listeners stop and start (no
  `SO_REUSEPORT`), so the restart is a short outage and long streams are cut after the
  drain. If the new binary fails to boot more than twice, the boot guard restores the
  previous binary (`rolled_back`) and exits 75 again. If a busy port moved the router on
  restart, the banner says so — run `atomic-router connect`.
- **Plugins**: with `[update] update_plugins = true` (default) every installed plugin
  whose source is this repo's previous release tag
  (`github:aimlapi/atomic-router:v<old>:<asset>`) is reinstalled from the new tag right
  after the binary comes back (a plugin built for the old 0.3.0 contract is incompatible
  with the v0.7.3 host's `atomic-router:provider@0.4.0` contract and is refreshed this
  way); a failure is
  recorded as `plugin_error` and never rolls the binary back.
- `[update] enabled = false` disables checks and downloads, and `POST /update/apply`
  answers 409 `conflict` `details.reason = "update_disabled"`;
  `check_interval_s = 0` keeps manual checks only. The full trust model is in
  [`spec/security.md`](../spec/security.md); signing and the release workflow in
  [`self-hosting.md`](./self-hosting.md#releases-and-update-signing).

### Plugin updates

Plugins you installed from a registry or from a GitHub release update on their own check
schedule (D265, D266); the router itself updates separately (§14 above).

- **Schedule.** `[update] plugin_check_interval_s = 21600` (6 h): one check per interval
  (with jitter). `0` keeps manual checks only (`admin_plugins_updates_check` / **Check for
  updates**); `[update] enabled = false` disables plugin updates entirely — no background
  check, no check op, no apply (ops answer 409 `conflict` `details.reason =
  "update_disabled"`, `admin_plugins_updates` reports `enabled: false`) and no plugin
  downloads.
- **Version source.** One conditional GET (`If-None-Match`) per registry index
  (`sync_interval_s = 21600`, [`registry.md`](./registry.md#caching-offline-and-trust));
  for a plugin installed from a direct `github:` source the router falls back to that
  repository's `/releases/latest` (one request per repo per check, cached tag table).
  `local:` installs are never offered an update.
- **What is offered.** An update is offered when the candidate version is newer than the
  installed one, its `contract` equals the host contract (`0.4.0`) and
  `min_router_version <=` the running router version — compatible rows drive
  `available_count`; incompatible candidates are shown with a reason but not applied
  (apply answers 409 `incompatible`, update-all skips them).
- **Manual apply only.** `admin_plugins_updates` (`GET /api/v1/admin/plugins/updates`)
  returns the cached `PluginsUpdates`; `admin_plugins_updates_check` (`POST
  /api/v1/admin/plugins/updates/check`) checks now and returns the same shape;
  `admin_plugins_update` (`POST /api/v1/admin/plugins/{plugin_id}/update`) installs the
  offered version and returns the updated `Plugin` (pre-flight `describe`, bytes verified,
  rollback on failure; 409 `no_update` | `incompatible` | `update_in_progress` |
  `update_disabled`, 502 `install_failed`); `admin_plugins_update_all` (`POST
  /api/v1/admin/plugins/update-all`) applies every compatible update dependency-first and
  returns `PluginUpdateAllResult` (per-plugin outcomes; a failure continues). The Admin UI
  Plugins page and Settings show the update badge, **Update** buttons, **Update all (N)**
  and the incompatible reason. `Plugin.update` carries the cached candidate on every
  `Plugin` response.

```sh
TOKEN=$(cat ~/.atomic-router/admin.token)
curl -sS -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8789/api/v1/admin/plugins/updates | jq .
curl -sS -X POST -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8789/api/v1/admin/plugins/updates/check | jq .
curl -sS -X POST -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8789/api/v1/admin/plugins/fal/update | jq .
curl -sS -X POST -H "Authorization: Bearer $TOKEN" http://127.0.0.1:8789/api/v1/admin/plugins/update-all | jq .
```

- **State is preserved.** Settings values, operator prices and the plugin `/data`
  directory survive an update (the same rules as reinstalling under the same key);
  `update_one` keeps the previous plugin on a checksum mismatch, a bad contract at
  download or a failed hook. Offline or failing registry checks back off (about 1 h) and
  keep the cached candidates.
- **Difference from `[update] update_plugins`.** `[update] update_plugins = true` only
  refreshes the *router repo's own* default plugin wasm (`aimlapi`) from the new router
  release tag after a binary update; plugin updates move registry/GitHub-installed
  plugins to newer versions on their own schedule, and share the `[update] enabled`
  master switch.

## 15. Usage analytics

The Admin UI **Analytics** page and one admin op aggregate the request records: tokens,
cost, latency and errors over a UTC time range, grouped by up to two dimensions and
optionally bucketed by hour/day/week/month.

- **Admin API**: `GET /api/v1/admin/analytics?source=requests&range=30d&bucket=day&group_by=model&order_by=cost_usd&order=desc&limit=100`.
  Add `&format=csv` (or `Accept: text/csv`) for a CSV export (RFC 4180, at most 50 000
  rows). `source=attempts` reads the attempt rows: provider (`plugin_id`), resolved model
  (`provider_model`), tool/media (`entry`), `kind`, `status`, `error_code`,
  `request_kind`. Requests and attempts are two views of the same money — never add the
  two totals together (`Σ requests.cost_usd == Σ attempts.cost_usd`).
- **MCP**: `admin_analytics_query` with the same arguments as JSON.
- **Arguments**: `range` (`24h|7d|30d|90d|all`, default `30d`), `from`/`to` (RFC 3339 or
  unix ms, `[from, to)` UTC), `bucket` (`none|hour|day|week|month`, default `none`),
  `group_by` (≤ 2 dims: requests `model,kind,status,wire_format,error_code`; attempts
  `plugin_id,provider_model,entry,kind,status,error_code,request_kind`), `order_by` /
  `order`, `limit` 1..=500 (default 100), `percentiles` (`p50,p95,p99`, opt-in), and
  filters `model`, `kind`, `request_kind`, `status`, `wire_format`, `error_code`,
  `plugin_id`, `provider_model`, `entry` (comma list = OR).
- **Response**: `totals` (always over the whole filtered range), flat `rows` (each row
  carries `bucket_start` when bucketed and its dimension keys; an empty bucketless,
  ungrouped query returns `rows: []`), `row_count`, `truncated`
  (narrow the range or coarsen the bucket when true), `source`, `from`/`to` (ISO and ms).
  Metrics: `requests`, `errors`, `error_rate`, `tokens_in`, `tokens_out`,
  `cached_tokens_in`, `cost_usd`, `latency_ms_avg`, `latency_ms_max` (+ `attempts` for
  `source=attempts`). `cost_usd` sums integer nano-USD, so it is exact to 9 decimals.

```sh
curl -sS -H "Authorization: Bearer $TOKEN" 'http://127.0.0.1:8789/api/v1/admin/analytics?source=attempts&group_by=plugin_id&range=30d&order_by=cost_usd' | jq .
curl -sS -H "Authorization: Bearer $TOKEN" 'http://127.0.0.1:8789/api/v1/admin/analytics?source=requests&group_by=model&bucket=day&range=7d&format=csv' > analytics.csv
```

- **Retention**: analytics read hourly rollups kept for `[telemetry]
  analytics_retention_days` (default 400, `0` = forever) and the raw records kept for
  `[telemetry] retention_days` (default 30). A range older than the raw window is still
  answered from the rollups; `percentiles` (raw `requests` rows, `status = ok`) are
  limited to the last 30 days of the requested range and at most 1,000,000 ok request
  values per aggregate (overflow → `null`), and rejected for `source=attempts` (400).
- **Limits**: unknown dimensions, filters not valid for the source, bad timestamps or
  `limit` outside 1..=500 are 400 `invalid_request` with `details.field`; a query that
  takes longer than 3 s is `timeout` 504 (`analytics query exceeded the 3000 ms deadline`,
  `details.deadline = "analytics_query_ms"`; the reader connection is interrupted, the
  writer is never blocked). Attribution: `source=requests` uses the requested model name (aliases
  stay as sent); `source=attempts` shows the provider that actually served the call and
  the tool/media entry name, and counts `requests` as a per-group distinct count — a
  request whose attempts fall in different groups is counted once in each, so rows and
  totals may over-count across groups.

## 16. Telemetry (planned, D255)

**No telemetry is sent in v0.7.3.** Anonymous usage telemetry is design-only (D255):
there is no client, no endpoint, no `[telemetry]` usage keys and no admin ops yet. The
planned design sends one anonymous snapshot a day (`atomic_router.usage/1`, ≤ 2 KiB:
version, OS/arch, run mode, request/error counts, surface and feature booleans — no
prompts, keys, model names or user ids) to a first-party collector
(`https://api.aimlapi.com/v1/oss/telemetry`, fallback
`https://telemetry.aimlapi.com/v1/ping`) with a public write-only token; the payload is
vendor-neutral, so a later release can switch to SigNoz or PostHog EU by config. Once
shipped, opt out with `DO_NOT_TRACK=1`, `ATOMIC_ROUTER_NO_TELEMETRY=1`, `[telemetry]
enabled = false` or the planned `atomic-router telemetry off` command. Until then there is no usage signal
beyond the public GitHub release download counts (no client code, no personal data). The
planned payload, what is never sent, retention and erasure:
[`privacy.md`](./privacy.md).

## 17. OAuth connections

A plugin can declare an OAuth setting (contract 0.4.0, `kind: "oauth"`): the router — not
the plugin — runs discovery (RFC 9728 protected resource metadata → RFC 8414/OIDC
authorization server metadata), dynamic client registration (RFC 7591), PKCE S256,
`state` and `iss` validation (RFC 9207), opens the browser, receives the loopback callback
`GET /oauth/callback` on the admin listener, refreshes access tokens single-flight with
rotation, and revokes best-effort on disconnect. The guest simply calls
`get_setting("oauth")` and receives the current access token (the host injects it into the
settings snapshot); with no grant, an expired token that cannot be refreshed, or after
`needs_reauth` the setting is absent and the guest returns `missing_setting` `oauth`. A
required `kind: "oauth"` setting does not block catalog sync: monid/fal/openrouter/aimlapi
`sync()` run keyless against public lists, and `atomic-mail-agentic`'s guest `sync()`
without a token is a no-op ok; connecting wakes the sync loop (D300).

- **Connect**: admin UI (plugin → Settings → OAuth control → Connect) or
  `admin_plugin_oauth_start` (a successful connect wakes the catalog sync so OAuth plugins
  populate their entries; D300) (`POST /api/v1/admin/plugins/{id}/oauth/start`, MCP
  `admin_plugin_oauth_start`) with `{"flow": "authorization_code"|"device_code"|"client_credentials",
  "open_browser": true, "scopes": [...]}`. The authorization URL is always returned;
  `browser_opened` says whether the router launched the default browser.
- **No browser / SSH**: set `ATOMIC_ROUTER_NO_BROWSER=1` (or `[oauth] open_browser = false`
  or pass `"open_browser": false`); open the URL anywhere and paste the full redirect URL
  into `admin_plugin_oauth_complete` (`POST …/oauth/complete {"redirect_url": "…"}`) or
  `atomic-router auth <plugin> --no-browser --complete '<url>'`.
- **Device code** (when the authorization server advertises
  `device_authorization_endpoint`): `start {"flow": "device_code"}` returns `user_code`,
  `verification_uri(_complete)` and `interval_s`; `admin_plugin_oauth_status` polls lazily
  (`slow_down` adds 5 s).
- **Client credentials**: `start {"flow": "client_credentials"}` completes synchronously;
  expiry repeats the grant.
- **Status**: `admin_plugin_oauth_status` (`GET /plugins/{id}/oauth`) →
  `{configured, connected, status, scope?, token_type?, expires_at?, connected_at?, issuer?,
  client_id?, redirect_uri?, last_error?, flow?}` — never tokens. Polls are lock-free; an
  expired access token is refreshed single-flight on read or reported `expired` /
  `needs_reauth` with `last_error` (never `connected`); an expired pending flow falls
  through to a still-connected grant (D300). A pending reconnect flow over a valid grant
  reports `connected: true` with `status: "pending"` and `flow` (D336), so the UI keeps
  Disconnect available and can cancel the flow.
- **Refresh / reconnect**: before every guest call the host refreshes when
  `expires_at - now <= refresh_skew_s` (default 60 s) and persists the rotated refresh
  token immediately; `invalid_grant`/`invalid_client`/401 marks `needs_reauth` and the
  UI/next call asks to Connect again (the stored client registration is reused); a
  transient refresh failure keeps the grant, persists `last_error` and reports `expired`
  until the next refresh succeeds (D300). Step-up
  (`insufficient_scope`) passes through as a `provider_error` (403) and the UI keeps the
  Reconnect control available (no auto step-up; Q90).
- **Cancel**: `admin_plugin_oauth_cancel` (`POST /plugins/{id}/oauth/cancel`, body `{}`,
  idempotent `{cancelled: bool}`) cancels pending flows without touching an existing grant
  (D336); the admin UI shows a Cancel button while a flow is pending — a misclicked
  Reconnect does not lock the control for `flow_timeout_s`.
- **Disconnect**: `admin_plugin_oauth_disconnect` (`DELETE /plugins/{id}/oauth`, idempotent
  `{removed: bool}`) revokes at `revocation_endpoint` (best effort) and deletes the grant
  and pending flows.
- **Tokens are never shown**: not in settings (`kind: "oauth"` value is `null`), not in
  any op response, not in records or logs; they live in `router.sqlite3` (0600).
- **Config** `[oauth]`: `open_browser = true`, `flow_timeout_s = 600` (60..=3600),
  `refresh_skew_s = 60` (0..=600), `redirect_uri = ""` (`""` =
  `http://127.0.0.1:<admin port>/oauth/callback`; an override must be https or loopback
  http). CLI: `atomic-router auth <plugin> [--flow …] [--no-browser] [--complete <url>]
  [--status] [--disconnect] [--timeout <s>]`.
