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
  hosts        TEXT NOT NULL,      -- JSON array of allowlisted hosts ('[]' for an incompatible row, D105)
  installed_at INTEGER NOT NULL,   -- unix ms
  updated_at   INTEGER NOT NULL,
  described_at INTEGER NOT NULL    -- unix ms of the last successful describe written to the catalog (D86); 0 for an incompatible row (D105)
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
  refreshed_at  INTEGER NOT NULL,  -- unix ms of the last describe/refresh that wrote this row (= plugins.described_at at that write); operator price edits do not change it (D109)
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
  refreshed_at  INTEGER NOT NULL,  -- unix ms of the last describe/refresh that wrote this row (= plugins.described_at at that write); operator price edits do not change it (D109)
  PRIMARY KEY (plugin_key, kind, local_name)
);

CREATE VIRTUAL TABLE entries_fts USING fts5(
  mcp_name, name, description, tags, schema_text,
  tokenize = 'unicode61'
);
-- mapping: mcp_name = entries.mcp_name, name = entries.local_name,
-- description = entries.description, tags = entries.tags joined with spaces,
-- schema_text = entries.input_schema text. Synced in the same transaction as entries;
-- rebuilt unconditionally at boot (DELETE + repopulate from entries, one transaction) (D104).

-- plugin skills only; bundled router skills are embedded in the binary, not rows (D65, D104)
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
  kind           TEXT NOT NULL,         -- 'model' | 'tool' | 'media' (D105)
  plugin_id      TEXT,                  -- installed id observed at attempt time (no FK)
  provider_model TEXT,                  -- declared name for kind=model
  entry          TEXT,                  -- manifest.name (plugin-local) for kind=tool|media, never mcp_name (D90)
  status         TEXT NOT NULL,         -- ok|error|timeout|cancelled
  http_status    INTEGER,
  latency_ms     INTEGER NOT NULL,
  tokens_in      INTEGER NOT NULL DEFAULT 0,
  tokens_out     INTEGER NOT NULL DEFAULT 0,
  cached_tokens_in INTEGER NOT NULL DEFAULT 0,
  cost_usd       REAL NOT NULL DEFAULT 0,
  usage          TEXT,                  -- JSON: {"measures": {...}} e.g. {"measures":{"seconds":3}} (D83, D105)
  error_code     TEXT,
  error_message  TEXT,
  started_at     INTEGER NOT NULL
);
CREATE INDEX request_attempts_request ON request_attempts(request_id);
