# Data shapes — storage, config, routes, admin, MCP, errors

The canonical shapes the architecture and flows refer to (D55, D62, D63, D67, D68, D71, D76,
D79–D95). Anything not here is in [`provider-contract.md`](./provider-contract.md). Every
JSON surface is snake_case (D95).

## 1. SQLite schema

One file, `<managed_dir>/router.sqlite3` (default `~/.atomic-router/router.sqlite3`), WAL,
foreign keys on, schema version in `PRAGMA user_version`, migrations in
`crates/store/migrations/NNNN_*.sql`. Only `store` touches it (D55). Child tables key on
`plugin_key` so an update (same key, new tag) keeps them (D80).

```sql
-- 0001_init.sql
CREATE TABLE plugins (
  id           TEXT PRIMARY KEY,   -- installed id: github:<org>/<repo>:<tag>:<asset> | local:<stem>
  plugin_key   TEXT NOT NULL UNIQUE, -- identity, one installed version: github:<org>/<repo>:<asset> | local:<stem>
  slug         TEXT NOT NULL UNIQUE, -- directory name under plugins/
  source       TEXT NOT NULL,      -- 'github' | 'local'
  source_ref   TEXT NOT NULL,      -- GitHub id at install, or the local path copied
  version      TEXT,               -- release tag (GitHub) or NULL (local)
  sha256       TEXT NOT NULL,      -- hex of module.wasm bytes
  status       TEXT NOT NULL,      -- 'active' | 'error' | 'incompatible'
  status_error TEXT,
  contract     TEXT NOT NULL,      -- descriptor.contract; '' when the type check failed (D84)
  hosts        TEXT NOT NULL,      -- JSON array of allowlisted hosts
  installed_at INTEGER NOT NULL,   -- unix ms
  updated_at   INTEGER NOT NULL,
  described_at INTEGER NOT NULL    -- unix ms of the last successful describe written to the catalog (D86)
);

CREATE TABLE settings (
  plugin_key    TEXT NOT NULL REFERENCES plugins(plugin_key) ON DELETE CASCADE,
  name          TEXT NOT NULL,
  kind          TEXT NOT NULL,     -- string|secret|bool|number|url
  required      INTEGER NOT NULL,  -- 0/1
  default_value TEXT,
  description   TEXT,
  value         TEXT,              -- operator value, TEXT-encoded; NULL = unset (use default)
  updated_at    INTEGER NOT NULL,
  PRIMARY KEY (plugin_key, name)
);

CREATE TABLE models (
  plugin_key    TEXT NOT NULL REFERENCES plugins(plugin_key) ON DELETE CASCADE,
  surface       TEXT NOT NULL,     -- chat|realtime|decision|audio_tts|audio_stt|embedding
  declared_name TEXT NOT NULL,
  name          TEXT NOT NULL,     -- canonical name after aliases (recomputed on alias changes)
  capabilities  TEXT NOT NULL,     -- JSON array, closed set (provider-contract.md)
  plugin_price  TEXT NOT NULL,     -- JSON price from the last describe()
  price         TEXT NOT NULL,     -- effective JSON price
  price_source  TEXT NOT NULL,     -- 'plugin' | 'operator'
  sort_price    REAL NOT NULL,     -- USD per canonical call; sentinel 1e30 = no rule (sorts last)
  refreshed_at  INTEGER NOT NULL,
  PRIMARY KEY (plugin_key, surface, declared_name)
);
CREATE INDEX models_name ON models(name);

CREATE TABLE entries (
  plugin_key    TEXT NOT NULL REFERENCES plugins(plugin_key) ON DELETE CASCADE,
  kind          TEXT NOT NULL,     -- 'tool' | 'media'
  local_name    TEXT NOT NULL,     -- manifest.name
  mcp_name      TEXT NOT NULL UNIQUE, -- registered, normalized (D64)
  description   TEXT NOT NULL,
  input_schema  TEXT NOT NULL,     -- JSON Schema object (serialized JSON)
  output_schema TEXT,
  tags          TEXT NOT NULL,     -- JSON array of strings
  plugin_price  TEXT NOT NULL,
  price         TEXT NOT NULL,
  price_source  TEXT NOT NULL,
  sort_price    REAL NOT NULL,     -- USD per `{calls: 1}`; sentinel 1e30 = no rule (D86)
  refreshed_at  INTEGER NOT NULL,
  PRIMARY KEY (plugin_key, kind, local_name)
);

CREATE VIRTUAL TABLE entries_fts USING fts5(
  mcp_name, name, description, tags, schema_text,
  tokenize = 'unicode61'
);
-- mapping: mcp_name = entries.mcp_name, name = entries.local_name,
-- description = entries.description, tags = entries.tags joined with spaces,
-- schema_text = entries.input_schema text. Synced in the same transaction as entries;
-- rebuilt unconditionally at boot (DELETE + repopulate from entries, one transaction).

CREATE TABLE skills (
  plugin_key  TEXT NOT NULL REFERENCES plugins(plugin_key) ON DELETE CASCADE,
  name        TEXT NOT NULL,
  description TEXT NOT NULL,
  files       TEXT NOT NULL,       -- JSON: [{ "path": "SKILL.md", "contents": "<utf8>" }]
  PRIMARY KEY (plugin_key, name)
);

CREATE TABLE aliases (
  alias      TEXT PRIMARY KEY,     -- name to rename
  target     TEXT NOT NULL,        -- canonical bare model name
  updated_at INTEGER NOT NULL
);

CREATE TABLE requests (
  id                TEXT PRIMARY KEY,   -- UUIDv7
  started_at        INTEGER NOT NULL,   -- unix ms
  finished_at       INTEGER NOT NULL,
  kind              TEXT NOT NULL,      -- chat|realtime|decision|audio_tts|audio_stt|embedding|mcp_tool
  wire_format       TEXT NOT NULL,      -- openai_chat|openai_responses|anthropic_messages|openai_realtime|openai_audio|openai_embeddings|decisions|mcp
  model             TEXT,               -- requested name as sent (NULL for opaque tools)
  status            TEXT NOT NULL,      -- ok|error|cancelled
  http_status       INTEGER,
  latency_ms        INTEGER NOT NULL,
  tokens_in         INTEGER NOT NULL DEFAULT 0,  -- uncached input tokens (D85)
  tokens_out        INTEGER NOT NULL DEFAULT 0,
  cached_tokens_in  INTEGER NOT NULL DEFAULT 0,  -- cached input tokens (separate from tokens_in)
  cost_usd          REAL NOT NULL DEFAULT 0,
  error_code        TEXT,
  error_message     TEXT,               -- <= 512 chars, never content or secrets
  attempts          INTEGER NOT NULL DEFAULT 0,
  tool_rounds       INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX requests_started_at ON requests(started_at);
CREATE INDEX requests_model ON requests(model);

CREATE TABLE request_attempts (
  id             TEXT PRIMARY KEY,      -- UUIDv7
  request_id     TEXT NOT NULL REFERENCES requests(id) ON DELETE CASCADE,
  attempt_index  INTEGER NOT NULL,      -- 0-based, in occurrence order within the request
  kind           TEXT NOT NULL,         -- 'model' | 'tool'
  plugin_id      TEXT,                  -- installed id observed at attempt time (no FK)
  provider_model TEXT,                  -- declared name for kind=model
  entry          TEXT,                  -- manifest.name (plugin-local) for kind=tool, never mcp_name (D90)
  status         TEXT NOT NULL,         -- ok|error|timeout|cancelled
  http_status    INTEGER,
  latency_ms     INTEGER NOT NULL,
  tokens_in      INTEGER NOT NULL DEFAULT 0,
  tokens_out     INTEGER NOT NULL DEFAULT 0,
  cached_tokens_in INTEGER NOT NULL DEFAULT 0,
  cost_usd       REAL NOT NULL DEFAULT 0,
  usage          TEXT,                  -- JSON: extra measures { "seconds": 3 }
  error_code     TEXT,
  error_message  TEXT,
  started_at     INTEGER NOT NULL
);
CREATE INDEX request_attempts_request ON request_attempts(request_id);
```

Retention: `[telemetry] retention_days = 30` (0 = keep forever); delete `requests` older
than the window (attempts cascade) at boot and every 24 h (D68).

## 2. Boot config (`config.toml`)

TOML, read once at start: `~/.atomic-router/config.toml`, overridable with the binary's only
argument `--config <path>` (D45, D71, D82). The default contents live in the repo at
`config/default.toml`, embedded in the binary and written on first boot if the file is
absent. It is the only configuration **file**; all other configuration is in the database
(D24). Unknown keys, bad TOML or bad values fail boot with a message naming the key (D82).

```toml
[listen]
data  = "127.0.0.1:8787"   # standardized APIs (D76); port 0 = OS-assigned
mcp   = "127.0.0.1:8788"   # MCP Streamable HTTP, endpoint /mcp
admin = "127.0.0.1:8789"   # REST under /api/v1/admin

[database]
path = "~/.atomic-router/router.sqlite3"

[paths]
managed_dir = "~/.atomic-router"

[plugins]
default = []               # plugin ids installed at boot when missing (D43, D77)

[timeouts]                 # ms unless suffixed _s (D59, D82) — scope table below
first_event_ms  = 30000
idle_ms         = 60000
total_ms        = 600000
tool_run_ms     = 60000
media_ms        = 300000
decision_ms     = 30000
audio_ms        = 300000
embedding_ms    = 30000
realtime_idle_s = 300
realtime_max_s  = 3600
describe_ms     = 5000
install_ms      = 30000

[limits]                   # (D59, D61, D68, D77, D82)
max_instances           = 64
max_realtime_sessions   = 16
body_limit_bytes        = 10485760
max_plugin_bytes        = 67108864
telemetry_queue         = 1024
tool_rounds             = 5
cpu_budget_ms           = 5000
memory_mib              = 256
refresh_min_interval_ms = 10000

[telemetry]
retention_days = 30        # 0 = keep forever
```

**Timeout scope** (D82):

| key | scope |
| --- | --- |
| `first_event_ms` | chat: one attempt, invoke start → first response event (non-streaming: whole attempt); realtime: session open, invoke start → first server event |
| `idle_ms` | chat after commit: max gap between response events → in-protocol error |
| `total_ms` | every non-realtime logical request: all rounds, attempts and pool-queue wait; expiry → `timeout` 504 before commit, in-protocol error after |
| `decision_ms`, `embedding_ms`, `audio_ms` | the whole attempt of that complete-only surface |
| `tool_run_ms`, `media_ms` | the whole opaque attempt for `surface = tool` / `media` |
| `realtime_idle_s`, `realtime_max_s` | realtime after open: max gap between events / total session |
| `describe_ms`, `install_ms` | one `describe()` call / one `install()` hook call |

Queue wait counts only against `total_ms`, never against an attempt deadline; an attempt
deadline starts when the invocation acquires an instance. Realtime sessions are bounded by
`realtime_max_s` / `realtime_idle_s` only (`first_event_ms` bounds the open); `total_ms`
and `idle_ms` do not apply. Pool: `max_instances` is a global cap on concurrently executing
wasm instances across all plugins; extra invocations wait in one global FIFO queue;
realtime sessions pin one instance and are capped at `max_realtime_sessions` (a 17th is 503
`overloaded` before upgrade). Aggregate memory ceiling: 64 × 256 MiB = 16 GiB.

There is no `[embeddings]` section in v1 (semantic search deferred, D70).

**Paths and bootstrap order** (D82):
- `~` in any path value expands to `$HOME`. `[paths] managed_dir` must be absolute or
  `~`-rooted. `[database] path` may be absolute/`~`-rooted (possibly outside `managed_dir`);
  a relative path resolves against `managed_dir`.
- `--config <path>` pointing at an absent file is a first boot: the embedded default is
  written there (parent directories created). A file that fails to parse → exit non-zero
  naming the key.
- First-boot order: parse config (absent → embedded default) → create `managed_dir`,
  `plugins/`, `models/` → write the default `config.toml` if absent → open the database
  (create, WAL, migrate) → load or create `admin.token` (32 random bytes hex, 0600) → bind
  the three listeners (`host:port`; port `0` accepted, actual addresses logged at INFO as
  `listening data=<addr> mcp=<addr> admin=<addr>`) → install `[plugins] default` → describe
  active plugins.

**Managed directory layout** (`~/.atomic-router/`):

```
config.toml                       boot config (written from the embedded default if absent)
router.sqlite3                    SQLite database (+ -wal, -shm)
admin.token                       admin bearer token, 32 random bytes hex, mode 0600 (first boot)
plugins/<slug>/module.wasm        the copied wasm component
plugins/<slug>/data/              the plugin's private data dir, the only WASI preopen (/data)
models/                           reserved (empty in v1)
```

`<slug>`: `github_<org>_<repo>__<asset>` or `local_<stem>`, lowercased, chars outside
`[a-z0-9._-]` → `_` (D77).

## 3. Pricing, usage and cost (D62, D85, D86)

- **Price descriptor** (stored as JSON in `models.price` / `entries.price`):
  `{"currency":"USD","rules":[{"measure":"input_tokens","rate":3.0,"per":1000000}]}`.
  Validation: USD only, `per > 0`, `rate >= 0`, ≤ 64 rules (`provider-contract.md`).
- **Usage** (reported by the module in the normalized `usage` block): `input_tokens`,
  `output_tokens`, `cached_input_tokens`, and `measures` — named counters for
  media/tools/realtime (`seconds`, `images`, `calls`). Convention (D85): `input_tokens` is
  uncached input, `cached_input_tokens` cached input; total prompt = their sum; modules
  normalize to it. Required per surface: see `provider-contract.md`.
- **Cost** = Σ `usage[measure] × rate / per` over the effective price rules; a measure with
  no rule costs 0. `telemetry` computes it; the module never does.
- **`sort_price` owner** (D86): the pure function `shared::price::sort_price(surface,
  &price)` computes the scalar; `catalog` calls it on every catalog write and `control`
  calls it on every operator price set/reset, writing the effective price and scalar
  together. **Canonical usage → `sort_price`**:

| surface | canonical usage |
| --- | --- |
| chat | `{input_tokens: 1000, output_tokens: 1000}` |
| embedding | `{input_tokens: 1000}` |
| decision | `{requests: 1}` |
| audio_tts, audio_stt, realtime | `{seconds: 60}` |
| tool, media entry | `{calls: 1}` |

  No matching rule → `sort_price` sentinel (1e30, sorts last). Ties: `plugin_id`, then
  declared name.
- **Operator edits**: `admin_models_set_price` / `admin_tools_set_price` set `price` and
  `price_source = 'operator'`; refresh overwrites only `price_source = 'plugin'` rows and
  always updates `plugin_price`; `admin_models_reset_price` / `admin_tools_reset_price`
  copy `plugin_price` back and set `price_source = 'plugin'`.

## 4. Error envelope (D67, D81)

`RouterError { kind, status, code, message, details? }`. For every router-originated error
`code = kind`; for `provider_error` `code` is the provider's `code` and `status` its
status. The complete closed set of kinds:

| kind | HTTP | when |
| --- | --- | --- |
| `invalid_request` | 400 | body is not JSON / no `model` / undecodable body / bad admin arguments / bad alias target / bad setting value / bad query parameter |
| `payload_too_large` | 413 | body > `body_limit_bytes` |
| `unsupported_media_type` | 415 | wrong content type |
| `unauthorized` | 401 | missing/wrong admin bearer token (REST admin only, D79) |
| `unknown_model` | 404 | no canonical model or alias by that name for the requested surface (after lazy refresh) |
| `not_found` | 404 | unknown route, record, plugin, alias, model/tool row or tool |
| `method_not_allowed` | 405 | wrong method on a known route |
| `configuration_error` | 400 | final failure is a missing required setting (module `provider-error` status 400, code `missing_setting`, message `<setting>`) |
| `conflict` | 409 | a registered `mcp_name` or a plugin `slug` already belongs to another plugin (D64, D86); alias shadowing is legal (D72) |
| `invalid_descriptor` | 400 | install/refresh descriptor validation failed (D84) |
| `invalid_skill` | 400 | install/refresh skill validation failed (D84) |
| `install_failed` | 502 | fetch, validation, describe or install-hook failure (admin op; `details.stage`) |
| `overloaded` | 503 | `max_realtime_sessions` reached (`details.limit`) |
| `chain_exhausted` | 502 | every target failed before commit and the last failure was a module protocol failure (no more specific kind) |
| `timeout` | 504 | a deadline hit before commit and no provider error applies (`details.deadline`) |
| `wasm_trap` | 502 | module trapped, exceeded `cpu_budget_ms`, or ran out of memory |
| `provider_error` | provider status | the provider's own error, message unchanged (D16) |
| `internal` | 500 | router bug |
| `cancelled` | 499 | client disconnected (record only) |

**Terminal-failure rule (last-failure-wins, D81)** — the same text in architecture §11 and
the flows: chain exhausted before commit → the last attempt's failure in its own kind:
provider error → `provider_error`; deadline (`first_event_ms` or the surface deadline) →
`timeout` 504; trap / `cpu_budget` / memory → `wasm_trap` 502; missing setting →
`configuration_error` 400; session limit → `overloaded` 503; module protocol failure
(undecodable or schema-less result envelope) → `chain_exhausted` 502; `total_ms` expiry
before commit → `timeout` 504 (`deadline: "total_ms"`). After commit: in-protocol error
event with code `timeout` for `idle_ms` / `total_ms`, no failover.

**`details` shapes** (object; omitted when none): `configuration_error {plugin_id,
setting}`; `invalid_request {field?}`; `unknown_model {model, surface}`; `not_found
{resource, id}`; `conflict {mcp_name?|slug?}`; `invalid_descriptor` / `invalid_skill
{errors: [string]}`; `install_failed {stage: "fetch"|"validate"|"describe"|"install"}`;
`overloaded {limit}`; `timeout {deadline}`.

Per-listener envelopes:

- **OpenAI** (Chat, Responses, Embeddings, Audio): `{"error":{"message":"…","type":"<code>","param":null,"code":"<code>"}}`
- **Anthropic Messages**: `{"type":"error","error":{"type":"<mapped>","message":"…"}}` —
  `400→invalid_request_error`, `401→authentication_error`, `403→permission_error`,
  `404→not_found_error`, `429→rate_limit_error`, everything else `api_error`.
- **Decisions**: `{"error":{"code":"…","message":"…"}}`
- **Admin REST** (and admin operations' MCP representation): `{"error":{"code":"…","message":"…","details":…?}}`
- **MCP**: JSON-RPC errors for protocol failures (`-32602` unknown tool / invalid params,
  `-32603` internal); a tool execution failure (including an admin tool's `RouterError`) is
  `CallToolResult { isError: true, content: [{type:"text", text:"{\"error\":{\"code\":\"…\",\"message\":\"…\",\"details\":…?}}"}] }`.
- **Mid-stream after commit**: OpenAI Chat SSE `data: {"error":{…}}\n\n` then close;
  OpenAI Responses `event: error\ndata: {"type":"error","code":"…","message":"…","param":null}\n\n`;
  Anthropic `event: error\ndata: {"type":"error","error":{"type":"api_error","message":"…"}}\n\n`;
  Realtime server event `{"type":"error","error":{"type":"server_error","code":"…","message":"…"}}`
  then WebSocket close 1011.

## 5. Data-plane route table (D76, D91, D92)

Listener `[listen] data`, default `127.0.0.1:8787`.

| method | path | surface | wire format |
| --- | --- | --- | --- |
| POST | `/v1/chat/completions` | chat | OpenAI Chat Completions |
| POST | `/v1/responses` | chat | OpenAI Responses |
| POST | `/v1/messages` | chat | Anthropic Messages |
| POST | `/v1/embeddings` | embedding | OpenAI embeddings |
| POST | `/v1/audio/speech` | audio_tts | OpenAI audio |
| POST | `/v1/audio/transcriptions` | audio_stt | OpenAI audio, `multipart/form-data` |
| POST | `/v1/decisions` | decision | Decisions API (below) |
| GET | `/v1/models` | listing | OpenAI shape; Anthropic shape iff `anthropic-version` or `x-api-key` header present |
| GET | `/v1/realtime?model=<name>` | realtime | OpenAI Realtime (WebSocket upgrade; 101 then JSON events) |

Detection is path-first. Anything else → 404 `not_found` in the OpenAI envelope; wrong
method → 405. Chat bodies are `application/json` only. `/v1/models` lists canonical names of
all standardized-surface models (chat, realtime, decision, audio, embedding) — never opaque
entries — deduplicated, sorted by `id` ascending. Shapes: OpenAI
`{"object":"list","data":[{"id","object":"model","created":0,"owned_by":"atomic-router"}]}`;
Anthropic `{"data":[{"id","display_name":"<id>","created_at":"1970-01-01T00:00:00Z","type":"model"}],"has_more":false,"first_id":<id|null>,"last_id":<id|null>}`
(`created_at` RFC 3339 string; empty list → `first_id`/`last_id` null).

**`POST /v1/decisions` wire (D92)** — request
`{"model":"<canonical name>","state":<any JSON>,"questions":[{"id","prompt","options":[{"value","description"?}]}]}`;
missing/empty `model` → 400 `invalid_request`; unknown model for surface `decision` → 404
`unknown_model`. The module payload is `atomic-router.decision.request/v1` without `model`
(`provider-contract.md`). Response
`{"answers":[{"question_id","type":"choice","choice","confidence","probabilities"}],"usage":{"input_tokens","output_tokens","cached_input_tokens"}}`
— the normalized response with `schema` stripped. Unknown top-level request fields go to
`extensions` (D88).

**`GET /v1/realtime` rejects before upgrade (D83)**, in the OpenAI envelope: missing/empty
`model` → 400 `invalid_request`; unknown model → 404 `unknown_model`;
`max_realtime_sessions` reached → 503 `overloaded`. After 101, a pre-commit failure is the
Realtime server `error` event + close 1011; the commit point is the first server event.

## 6. Admin operations (D63, D79, D93)

Listener `[listen] admin`, default `127.0.0.1:8789`, prefix `/api/v1/admin`; every REST
request carries `Authorization: Bearer <token>` from `<managed_dir>/admin.token` (D69,
D79). The 19 `admin_*` MCP tools ride the any-key MCP plane (D79). Path parameters are
percent-encoded; `{plugin_id}` accepts `plugins.id` or `plugins.plugin_key` (resolved by id
then key). Request and response bodies are JSON, snake_case; every list is
`{"items":[...]}`. **MCP admin tool mapping** (D93): each MCP tool takes one flat JSON
argument object whose properties are the union of the operation's path, query and body
fields under the same names; it returns the REST response JSON as MCP text content, and a
`RouterError` as `CallToolResult{isError:true}` with the error JSON text (D67/D81). The MCP
tool names are the **first** column of the table.

**Response shapes** (fields without `?` are always present; `| null` = nullable):

```
Plugin      { id, plugin_key, slug, source: "github"|"local", source_ref, version: string|null,
              sha256, status: "active"|"error"|"incompatible", status_error: string|null,
              contract, hosts: [string], installed_at, updated_at, described_at }
Descriptor  the descriptor JSON view in provider-contract.md (input_schema/output_schema are objects)
SettingDesc { name, kind: "string"|"secret"|"bool"|"number"|"url", required: bool,
              default: string|null, description: string|null }
Setting     { plugin_id, plugin_key, name, kind, required, default: string|null,
              description: string|null, value: string|null }
Alias       { alias, target, updated_at }
Model       { plugin_id, plugin_key, surface, declared_name, name, capabilities: [string],
              plugin_price: Price, price: Price, price_source: "plugin"|"operator",
              sort_price: number, refreshed_at }
ToolEntry   { plugin_id, plugin_key, kind: "tool"|"media", local_name, mcp_name, description,
              input_schema: object, output_schema: object|null, tags: [string],
              plugin_price: Price, price: Price, price_source, sort_price: number, refreshed_at }
SearchItem  { name, description, plugin_id, score }            // name = registered mcp_name
Record      { id, started_at, finished_at, kind, wire_format, model: string|null,
              status: "ok"|"error"|"cancelled", http_status: number|null, latency_ms,
              tokens_in, tokens_out, cached_tokens_in, cost_usd, error_code: string|null,
              error_message: string|null, attempts, tool_rounds }
Attempt     { id, request_id, attempt_index, kind: "model"|"tool", plugin_id: string|null,
              provider_model: string|null, entry: string|null, status, http_status: number|null,
              latency_ms, tokens_in, tokens_out, cached_tokens_in, cost_usd,
              usage: object|null, error_code: string|null, error_message: string|null, started_at }
Price       { currency: "USD", rules: [{ measure, rate, per }] }
```

`Setting.value` is the operator value; for `kind = secret` it is `"••••"` when set and
masked, `null` when unset. In `admin_records_list` order is `started_at DESC`.

| # | MCP admin tool | REST | request → response |
| --- | --- | --- | --- |
| 1 | `admin_plugins_list` | GET `/plugins` | — → `{"items":[Plugin]}` |
| 2 | `admin_plugins_get` | GET `/plugins/{plugin_id}` | — → `{"plugin":Plugin,"descriptor":Descriptor|null,"settings":[SettingDesc]}` (descriptor null for `incompatible`) |
| 3 | `admin_plugins_install` | POST `/plugins` | body `{"source":"github:org/repo:tag:asset" \| "/abs/file.wasm"}` → `Plugin` (status may be `incompatible`) |
| 4 | `admin_plugins_remove` | DELETE `/plugins/{plugin_id}` | — → `{"removed":true}` (data dir removed too) |
| 5 | `admin_plugins_refresh` | POST `/plugins/{plugin_id}/refresh` | — → `Plugin` |
| 6 | `admin_settings_list` | GET `/settings` | query `plugin_id?`, `reveal?` (bool, default false) → `{"items":[Setting]}` |
| 7 | `admin_settings_set` | PUT `/settings/{plugin_id}/{name}` | body `{"value":"…"}` → `Setting` (validates kind, D73) |
| 8 | `admin_aliases_list` | GET `/aliases` | — → `{"items":[Alias]}` |
| 9 | `admin_aliases_set` | PUT `/aliases/{alias}` | body `{"target":"…"}` → `Alias` (validates target, D72) |
| 10 | `admin_aliases_remove` | DELETE `/aliases/{alias}` | — → `{"removed":true}` |
| 11 | `admin_models_list` | GET `/models` | — → `{"items":[Model]}` (includes `capabilities`, D86) |
| 12 | `admin_models_set_price` | PUT `/models/{plugin_id}/{surface}/{declared_name}/price` | body `{"price":Price}` → `Model` |
| 13 | `admin_models_reset_price` | DELETE `/models/{plugin_id}/{surface}/{declared_name}/price` | — → `Model` |
| 14 | `admin_tools_list` | GET `/tools` | — → `{"items":[ToolEntry]}` |
| 15 | `admin_tools_search` | GET `/tools/search` | query `q`, `limit?` (1..50, default 10) → `{"items":[SearchItem]}` ranked as `search_tool` |
| 16 | `admin_tools_set_price` | PUT `/tools/{plugin_id}/{kind}/{local_name}/price` | body `{"price":Price}` → `ToolEntry` |
| 17 | `admin_tools_reset_price` | DELETE `/tools/{plugin_id}/{kind}/{local_name}/price` | — → `ToolEntry` |
| 18 | `admin_records_list` | GET `/records` | query `limit?` (1..500, default 50), `before?` (unix ms, exclusive upper bound on `started_at`), `model?`, `kind?`, `status?` → `{"items":[Record]}` |
| 19 | `admin_records_get` | GET `/records/{id}` | — → `{"request":Record,"attempts":[Attempt]}` |

Unknown plugin/alias/model/tool/record row → 404 `not_found`; bad query or body values →
400 `invalid_request`; install/refresh failures per D84 (`invalid_descriptor`,
`invalid_skill`, `install_failed`); duplicate `mcp_name`/`slug` → 409 `conflict`.

**`#[admin_op]` macro contract** (D37, D63, D93; `crates/control-macros`):
`#[admin_op(mcp = "admin_plugins_get", method = "GET", path = "/plugins/{plugin_id}")]`
on one `async fn(&self, args: Args) -> Result<Output, RouterError>` on `Control`. `Args`
is the single argument struct (`Deserialize + JsonSchema`); each field carries `#[arg(path)]`,
`#[arg(query)]` or `#[arg(body)]` (default: query for GET/DELETE, body for POST/PUT), with
the name and type of the shape table; optional fields are `Option<T>`. The macro generates
the axum route under `/api/v1/admin` (percent-decoded path params, REST bearer check in
`control::auth`), maps extraction failures to 400 `invalid_request`, returns `Ok(Output)` as
the REST JSON body (200), and registers the MCP tool `mcp` whose input schema is the flat
union of the path/query/body fields with the same JSON result and the `RouterError` mapping
above.

The `search_tool` MCP tool (not an admin op) is `{"query": string, "limit"?: 1..50}` → text
content JSON `{"results":[{"name","description","plugin_id","score"}]}`. Query handling
(D86/NT-9): split `query` on whitespace, wrap each term as an FTS5 quoted phrase (double
`"` inside a term), AND them; empty/whitespace query → `{"results":[]}`; `limit` default
10, values outside 1..50 clamped. Ranked by `bm25(entries_fts)` ascending (lower is
better; `score` = the raw bm25 value); ties by `mcp_name` ascending. `name` is the
registered `mcp_name` — the value `tools/call` takes.

## 7. MCP server (D32, D41, D63, D64, D70, D75, NT-10, NT-18)

- **Revision** 2026-07-28 (stateless; protocol version and client capabilities travel per
  request), implemented with `rmcp` 3.17.0, **Streamable HTTP** at
  `http://127.0.0.1:8788/mcp`; any key or none (D15). Server name `atomic-router`, server
  version = binary version.
- **Capabilities**: `tools` (`listChanged: false` — no change notifications in v1; clients
  re-list after install/remove), `resources` (skills), extension
  `io.modelcontextprotocol/skills`.
- **`instructions`** (static): names the bundled skills (`atomic-router`, `add-a-plugin`),
  says to read them via `skills/get` + `resources/read`, and points at `search_tool` for
  tools. Nothing is injected into model requests (D47) except the catalog tool merge of
  D88.
- **Tools**: `tools/list` is paginated (page size 100; cursor is an opaque string; total
  order is `name` ascending byte order) and lists every catalog entry by registered MCP
  name with its manifest's `description` and `inputSchema` (object, parsed from the stored
  JSON text), plus `search_tool` and the 19 `admin_*` tools. `tools/call` resolves an entry
  by `mcp_name` and runs it (`surface = entry.kind`, `entry = manifest.name`, full opaque
  envelope, D90); unknown name → JSON-RPC `-32602`. Admin tool calls → `control` (D79).
- **Router-owned tool names contain no `__`**: `search_tool`, `admin_<resource>_<verb>`;
  plugin tool names always contain `__` (D64), except that hash truncation may drop it
  (D86; collisions are caught by the `mcp_name` UNIQUE key + `conflict`).
- **Skills**: `skills/list` → `{"skills":[{"name","description","uri"}]}` with root URI
  `skill://<owner>/<skill>`; `skills/get` takes `{"uri":"skill://<owner>/<skill>"}` → 
  `{"name","description","files":[{"path","uri"}]}`; `resources/read` on
  `skill://<owner>/<skill>/<path>` where `<owner>` is `router` (bundled) or the plugin slug.
  Skill names are unique per owner (`skills(plugin_key, name)`); two owners may share a
  name. Bundled skills: `atomic-router`, `add-a-plugin`.

## 8. Request record shape (D68, D85, NT-12)

One `requests` row per client operation that reaches a provider or runs a catalog tool:
standardized API calls (chat, decision, audio, embedding; one row per realtime session) and
MCP `tools/call` on a catalog entry. Failover attempts, tool-resolution model rounds, tool
runs and one realtime session attempt are `request_attempts` rows on the same request.
`tools/list`, `search_tool`, skills, admin operations are not recorded. `id` is UUIDv7 and
is also the `X-Request-Id` response header. **`X-Request-Id` scope** (NT-12): `ingress`
allocates a UUIDv7 for every data-plane request (all routes, including `/v1/models` and
error responses) and `mcp` allocates one for every `tools/call`; the header is on that HTTP
response (the 101 for realtime included). When a `requests` row is written its `id` equals
the header; otherwise the header is a fresh UUIDv7 with no row. Admin REST responses and
other MCP methods carry no `X-Request-Id`. No prompt or response content is stored;
`error_message` is ≤ 512 chars and never contains a secret. A full `telemetry_queue`
(1024) drops the record, never blocks a request, and logs a WARN plus increments the drop
counter (D55, D89).

## 9. Defaults at a glance

| thing | default | ADR |
| --- | --- | --- |
| data / MCP / admin ports | 8787 / 8788 / 8789 on 127.0.0.1 (port 0 = OS-assigned) | D71, D82 |
| managed directory | `~/.atomic-router` | D71 |
| database | `~/.atomic-router/router.sqlite3` | D71 |
| timeouts | `first_event_ms` 30000, `idle_ms` 60000, `total_ms` 600000, `tool_run_ms` 60000, `media_ms` 300000, `decision_ms` 30000, `audio_ms` 300000, `embedding_ms` 30000, `realtime_idle_s` 300, `realtime_max_s` 3600, `describe_ms` 5000, `install_ms` 30000 (scopes in §2) | D59, D82 |
| limits | `max_instances` 64, `max_realtime_sessions` 16, `body_limit_bytes` 10485760, `max_plugin_bytes` 67108864, `telemetry_queue` 1024, `tool_rounds` 5, `cpu_budget_ms` 5000, `memory_mib` 256, `refresh_min_interval_ms` 10000 | D59, D61, D77, D82 |
| retention | 30 days | D68 |
| MCP tool name limit | 64 chars, `[a-z0-9_-]` | D64 |
| skills | ≤ 16 per plugin; ≤ 32 files, ≤ 128 KiB per skill | D65 |
| admin ops | 19 | D63 |
