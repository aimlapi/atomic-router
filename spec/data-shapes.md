# Data shapes — storage, config, routes, admin, MCP, errors

The canonical shapes the architecture and flows refer to (D55, D62, D63, D67, D68, D71, D76).
Anything not here is in [`provider-contract.md`](./provider-contract.md).

## 1. SQLite schema

One file, `<managed_dir>/router.sqlite3` (default `~/.atomic-router/router.sqlite3`), WAL,
foreign keys on, schema version in `PRAGMA user_version`, migrations in
`crates/store/migrations/NNNN_*.sql`. Only `store` touches it (D55).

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
  contract     TEXT NOT NULL,      -- descriptor.contract
  hosts        TEXT NOT NULL,      -- JSON array of allowlisted hosts
  installed_at INTEGER NOT NULL,   -- unix ms
  updated_at   INTEGER NOT NULL
);

CREATE TABLE settings (
  plugin_id     TEXT NOT NULL REFERENCES plugins(id) ON DELETE CASCADE,
  name          TEXT NOT NULL,
  kind          TEXT NOT NULL,     -- string|secret|bool|number|url
  required      INTEGER NOT NULL,  -- 0/1
  default_value TEXT,
  description   TEXT,
  value         TEXT,              -- operator value, TEXT-encoded; NULL = unset (use default)
  updated_at    INTEGER NOT NULL,
  PRIMARY KEY (plugin_id, name)
);

CREATE TABLE models (
  plugin_id     TEXT NOT NULL REFERENCES plugins(id) ON DELETE CASCADE,
  surface       TEXT NOT NULL,     -- chat|realtime|decision|audio_tts|audio_stt|embedding
  declared_name TEXT NOT NULL,
  name          TEXT NOT NULL,     -- canonical name after aliases (recomputed on alias changes)
  capabilities  TEXT NOT NULL,     -- JSON array, closed set (provider-contract.md)
  plugin_price  TEXT NOT NULL,     -- JSON price from the last describe()
  price         TEXT NOT NULL,     -- effective JSON price
  price_source  TEXT NOT NULL,     -- 'plugin' | 'operator'
  sort_price    REAL NOT NULL,     -- USD per canonical call; a huge sentinel (1e30) = no rule (sorts last)
  refreshed_at  INTEGER NOT NULL,
  PRIMARY KEY (plugin_id, surface, declared_name)
);
CREATE INDEX models_name ON models(name);

CREATE TABLE entries (
  plugin_id     TEXT NOT NULL REFERENCES plugins(id) ON DELETE CASCADE,
  kind          TEXT NOT NULL,     -- 'tool' | 'media'
  local_name    TEXT NOT NULL,     -- manifest.name
  mcp_name      TEXT NOT NULL UNIQUE, -- registered, normalized (D64)
  description   TEXT NOT NULL,
  input_schema  TEXT NOT NULL,     -- JSON Schema (serialized JSON)
  output_schema TEXT,
  tags          TEXT NOT NULL,     -- JSON array of strings
  plugin_price  TEXT NOT NULL,
  price         TEXT NOT NULL,
  price_source  TEXT NOT NULL,
  refreshed_at  INTEGER NOT NULL,
  PRIMARY KEY (plugin_id, kind, local_name)
);

CREATE VIRTUAL TABLE entries_fts USING fts5(
  mcp_name UNINDEXED,
  name,
  description,
  tags,
  schema_text,
  tokenize = 'unicode61'
); -- kept in sync with entries in the same transaction; rebuilt at boot if counts differ

CREATE TABLE skills (
  plugin_id   TEXT NOT NULL REFERENCES plugins(id) ON DELETE CASCADE,
  name        TEXT NOT NULL,
  description TEXT NOT NULL,
  files       TEXT NOT NULL,       -- JSON: [{ "path": "SKILL.md", "contents": "<utf8>" }]
  PRIMARY KEY (plugin_id, name)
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
  tokens_in         INTEGER NOT NULL DEFAULT 0,
  tokens_out        INTEGER NOT NULL DEFAULT 0,
  cached_tokens_in  INTEGER NOT NULL DEFAULT 0,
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
  plugin_id      TEXT,
  provider_model TEXT,                  -- declared name for kind=model
  entry          TEXT,                  -- registered mcp_name for kind=tool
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
argument `--config <path>` (D45, D71). The default contents live in the repo at
`config/default.toml`, embedded in the binary and written on first boot if the file is
absent. It is the only configuration **file**; all other configuration is in the database
(D24).

```toml
[listen]
data  = "127.0.0.1:8787"   # standardized APIs (D76)
mcp   = "127.0.0.1:8788"   # MCP Streamable HTTP, endpoint /mcp
admin = "127.0.0.1:8789"   # REST under /api/v1/admin

[database]
path = "~/.atomic-router/router.sqlite3"

[paths]
managed_dir = "~/.atomic-router"

[plugins]
default = []               # plugin ids installed at boot when missing (D43, D77)

[timeouts]                 # ms unless suffixed _s (D59)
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

[limits]                   # (D59, D61, D68, D77)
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

There is no `[embeddings]` section in v1 (semantic search deferred, D70). Relative paths
resolve against `managed_dir`.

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

## 3. Pricing, usage and cost (D62)

- **Price descriptor** (stored as JSON in `models.price` / `entries.price`):
  `{"currency":"USD","rules":[{"measure":"input_tokens","rate":3.0,"per":1000000}]}`.
- **Usage** (reported by the module in the normalized `usage` block): `input_tokens`,
  `output_tokens`, `cached_input_tokens`, and `measures` — arbitrary named counters for
  media/tools/realtime (e.g. `seconds`, `images`, `calls`).
- **Cost** = Σ `usage[measure] × rate / per` over the effective price rules; a measure with
  no rule costs 0. `telemetry` computes it; the module never does.
- **Canonical usage → `sort_price`** (computed by `control` on write):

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

## 4. Error envelope (D67)

`RouterError { kind, status, code, message, details? }`.

| kind | HTTP | when |
| --- | --- | --- |
| `invalid_request` | 400 | body is not JSON / no `model` / undecodable body / bad admin arguments / bad alias target / bad setting value |
| `payload_too_large` | 413 | body > `body_limit_bytes` |
| `unsupported_media_type` | 415 | wrong content type |
| `unauthorized` | 401 | missing/wrong admin bearer token |
| `unknown_model` | 404 | no canonical model or alias by that name (after lazy refresh) |
| `not_found` | 404 | unknown route, record, plugin, alias or tool |
| `method_not_allowed` | 405 | wrong method on a known route |
| `configuration_error` | 400 | `missing_setting` (details: plugin, setting) is the final failure |
| `conflict` | 409 | alias cycle/shadow conflict, tool-name collision, duplicate record |
| `chain_exhausted` | 502 | every target failed before commit, last failure not a provider error |
| `timeout` | 504 | a deadline hit and there is no provider error to pass through |
| `wasm_trap` | 502 | module trapped, exceeded `cpu_budget_ms`, or ran out of memory |
| `provider_error` | provider status | the provider's own error, message unchanged (D16) |
| `internal` | 500 | router bug |
| `cancelled` | 499 | client disconnected (record only) |

Per-listener envelopes:

- **OpenAI** (Chat, Responses, Embeddings, Audio):
  `{"error":{"message":"…","type":"<code>","param":null,"code":"<code>"}}`
- **Anthropic Messages**: `{"type":"error","error":{"type":"<mapped>","message":"…"}}` —
  `400→invalid_request_error`, `401→authentication_error`, `403→permission_error`,
  `404→not_found_error`, `429→rate_limit_error`, everything else `api_error`.
- **Decisions**: `{"error":{"code":"…","message":"…"}}`
- **Admin REST**: `{"error":{"code":"…","message":"…","details":…}}`
- **MCP**: JSON-RPC errors for protocol failures (`-32602` unknown tool / invalid params,
  `-32603` internal); a tool execution failure is
  `CallToolResult { isError: true, content: [{type:"text", text:"{\"error\":{\"code\":\"…\",\"message\":\"…\"}}"}] }`.
- **Mid-stream after commit**: OpenAI Chat SSE `data: {"error":{…}}\n\n` then close;
  OpenAI Responses `event: error\ndata: {"type":"error","code":"…","message":"…","param":null}\n\n`;
  Anthropic `event: error\ndata: {"type":"error","error":{"type":"api_error","message":"…"}}\n\n`;
  Realtime server event `{"type":"error","error":{"type":"server_error","code":"…","message":"…"}}`
  then WebSocket close 1011.

## 5. Data-plane route table (D76)

Listener `[listen] data`, default `127.0.0.1:8787`.

| method | path | surface | wire format |
| --- | --- | --- | --- |
| POST | `/v1/chat/completions` | chat | OpenAI Chat Completions |
| POST | `/v1/responses` | chat | OpenAI Responses |
| POST | `/v1/messages` | chat | Anthropic Messages |
| POST | `/v1/embeddings` | embedding | OpenAI embeddings |
| POST | `/v1/audio/speech` | audio-tts | OpenAI audio |
| POST | `/v1/audio/transcriptions` | audio-stt | OpenAI audio, `multipart/form-data` |
| POST | `/v1/decisions` | decision | Decisions API |
| GET | `/v1/models` | listing | OpenAI shape; Anthropic shape iff `anthropic-version` or `x-api-key` header present |
| GET | `/v1/realtime?model=<name>` | realtime | OpenAI Realtime (WebSocket upgrade; 101 then JSON events) |

Detection is path-first. Anything else → 404 `not_found` in the OpenAI envelope; wrong
method → 405. Chat bodies are `application/json` only. `/v1/models` lists canonical names of
all standardized-surface models (chat, realtime, decision, audio, embedding) — never opaque
entries.

## 6. Admin operations (D63)

Listener `[listen] admin`, default `127.0.0.1:8789`, prefix `/api/v1/admin`, every request
`Authorization: Bearer <token>` from `<managed_dir>/admin.token` (D69). Path parameters are
percent-encoded (plugin ids contain `:` and `/`). Request and response bodies are JSON.
Lists return `{"items": [...]}`. MCP tool names are identical to the table's last column.

| MCP admin tool | REST | request → response |
| --- | --- | --- |
| `admin_plugins_list` | GET `/plugins` | — → plugins (descriptor summary, status, sha256) |
| `admin_plugins_get` | GET `/plugins/{id}` | — → plugin + descriptor + settings descriptor |
| `admin_plugins_install` | POST `/plugins` | `{"source":"github:org/repo:tag:asset" \| "/abs/file.wasm"}` → plugin |
| `admin_plugins_remove` | DELETE `/plugins/{id}` | — → `{"removed":true}` (data dir removed too) |
| `admin_plugins_refresh` | POST `/plugins/{id}/refresh` | — → plugin |
| `admin_settings_list` | GET `/settings` | `?plugin_id=&reveal=` → settings, secrets masked `"••••"` unless `reveal=true` |
| `admin_settings_set` | PUT `/settings/{plugin_id}/{name}` | `{"value":"…"}` → setting (validates kind) |
| `admin_aliases_list` | GET `/aliases` | — → aliases |
| `admin_aliases_set` | PUT `/aliases/{alias}` | `{"target":"…"}` → alias (validates target, D72) |
| `admin_aliases_remove` | DELETE `/aliases/{alias}` | — → `{"removed":true}` |
| `admin_models_list` | GET `/models` | — → models with canonical name, chain order, price, sort_price |
| `admin_models_set_price` | PUT `/models/{plugin_id}/{model}/price` | `{"price":{…}}` → model |
| `admin_models_reset_price` | DELETE `/models/{plugin_id}/{model}/price` | — → model |
| `admin_tools_list` | GET `/tools` | — → entries (manifest, mcp_name, price) |
| `admin_tools_search` | GET `/tools/search` | `?q=&limit=` → ranked entries (same as `search_tool`) |
| `admin_tools_set_price` | PUT `/tools/{plugin_id}/{tool}/price` | `{"price":{…}}` → entry |
| `admin_tools_reset_price` | DELETE `/tools/{plugin_id}/{tool}/price` | — → entry |
| `admin_records_list` | GET `/records` | `?limit=&before=&model=&kind=&status=` (limit default 50, max 500; `before` = started_at upper bound) → requests |
| `admin_records_get` | GET `/records/{id}` | — → request + its attempts |

The `search_tool` MCP tool (not an admin op) is `{"query": string, "limit"?: 1..50}` → text
content JSON `{"results":[{"name","description","plugin_id","score"}]}` ranked by
`bm25(entries_fts)` ascending, default limit 10.

## 7. MCP server (D32, D41, D63, D64, D70, D75)

- **Revision** 2026-07-28 (stateless; protocol version and client capabilities travel per
  request), implemented with `rmcp` 3.17.0, **Streamable HTTP** at
  `http://127.0.0.1:8788/mcp`; any key or none (D15). Server name `atomic-router`, server
  version = binary version.
- **Capabilities**: `tools` (`listChanged: true`), `resources` (skills), extension
  `io.modelcontextprotocol/skills`.
- **`instructions`** (static): names the bundled skills (`atomic-router`, `add-a-plugin`),
  says to read them via `skills/get` + `resources/read`, and points at `search_tool` for
  tools. Nothing is injected into model requests (D47).
- **Tools**: `tools/list` is paginated (page 100, opaque cursor) and lists every catalog
  entry by registered MCP name with its manifest's `description` and `inputSchema`, plus
  `search_tool` and the 19 `admin_*` tools. `tools/call` resolves an entry by `mcp_name` and
  runs it (`surface = tool | media`, D66); unknown name → JSON-RPC `-32602`.
- **Router-owned tool names contain no `__`**: `search_tool`, `admin_<resource>_<verb>`.
  Plugin tool names always contain `__` (D64).
- **Skills**: `skills/list` → `{"skills":[{"name","description","uri"}]}`; `skills/get` →
  `{"name","description","files":[{"path","uri"}]}`; `resources/read` on
  `skill://<owner>/<skill>/<path>` where `<owner>` is `router` (bundled) or the plugin slug.
  Bundled skills: `atomic-router`, `add-a-plugin`.

## 8. Request record shape (D68)

One `requests` row per client operation that reaches a provider or runs a catalog tool:
standardized API calls (chat, decision, audio, embedding; one row per realtime session) and
MCP `tools/call` on a catalog entry. Failover attempts, tool-resolution model rounds and
tool runs are `request_attempts` rows on the same request. `tools/list`, `search_tool`,
skills, admin operations are not recorded. `id` is UUIDv7 and is also returned as the
`X-Request-Id` response header. No prompt or response content is stored; `error_message` is
≤ 512 chars and never contains a secret.

## 9. Defaults at a glance

| thing | default | ADR |
| --- | --- | --- |
| data / MCP / admin ports | 8787 / 8788 / 8789 on 127.0.0.1 | D71 |
| managed directory | `~/.atomic-router` | D71 |
| database | `~/.atomic-router/router.sqlite3` | D71 |
| timeouts | `first_event_ms` 30000, `idle_ms` 60000, `total_ms` 600000, `tool_run_ms` 60000, `media_ms` 300000, `decision_ms` 30000, `audio_ms` 300000, `embedding_ms` 30000, `realtime_idle_s` 300, `realtime_max_s` 3600 | D59 |
| limits | `max_instances` 64, `max_realtime_sessions` 16, `body_limit_bytes` 10485760, `max_plugin_bytes` 67108864, `telemetry_queue` 1024, `tool_rounds` 5, `cpu_budget_ms` 5000, `memory_mib` 256, `refresh_min_interval_ms` 10000 | D59, D61, D77 |
| retention | 30 days | D68 |
| MCP tool name limit | 64 chars, `[a-z0-9_-]` | D64 |
| skills | ≤ 16 per plugin; ≤ 32 files, ≤ 128 KiB per skill | D65 |
| admin ops | 19 | D63 |
