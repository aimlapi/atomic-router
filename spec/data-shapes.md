# Data shapes — storage, config, routes, admin, MCP, errors

The canonical shapes the architecture and flows refer to (D55, D62, D63, D67, D68, D71, D76,
D79–D309). Anything not here is in [`provider-contract.md`](./provider-contract.md). Every
JSON surface is snake_case (D95, D105); the one exception is MCP content blocks passed
verbatim (`mimeType`, D105).

## 1. SQLite schema

One file, `<managed_dir>/router.sqlite3` (default `~/.atomic-router/router.sqlite3`), WAL,
foreign keys on, schema version in `PRAGMA user_version`, migrations in
`crates/store/migrations/NNNN_*.sql`. Only `store` touches it (D55). The database file and
its `-wal`/`-shm` sidecars are created mode `0600` and tightened to `0600` on every open
and at boot (POSIX permissions, no encryption at rest, D135). Child tables key on
`plugin_key` so an update (same key, new tag) keeps them (D80).

```sql
-- 0001_init.sql
CREATE TABLE plugins (
  id           TEXT PRIMARY KEY,   -- installed id: github:<org>/<repo>:<tag>:<asset> | local:<stem>
  plugin_key   TEXT NOT NULL UNIQUE, -- identity, one installed version: github:<org>/<repo>:<asset> | local:<stem>
  slug         TEXT NOT NULL UNIQUE, -- directory name under plugins/
  source       TEXT NOT NULL,      -- 'github' | 'local'
  source_ref   TEXT NOT NULL,      -- GitHub id at install, or the local path copied
  version      TEXT,               -- release tag (GitHub; <id>-vX.Y.Z or legacy vX.Y.Z, D344) or NULL (local)
  sha256       TEXT NOT NULL,      -- hex of module.wasm bytes
  status       TEXT NOT NULL,      -- 'active' | 'error' | 'incompatible'
  status_error TEXT,
  contract     TEXT NOT NULL,      -- descriptor.contract; '' when the type check failed (D84)
  hosts        TEXT NOT NULL,      -- JSON array of allowlisted hosts: host[:port] or scheme://host[:port] (D225); '[]' for an incompatible row, D105
  installed_at INTEGER NOT NULL,   -- unix ms
  updated_at   INTEGER NOT NULL,
  described_at INTEGER NOT NULL,   -- unix ms of the last successful describe written to the catalog (D86); 0 for an incompatible row (D105)
  -- 0004_dynamic_catalogs_dependencies.sql (D147, D148)
  dependencies  TEXT NOT NULL DEFAULT '[]', -- JSON array of declared dependency ids, as written in describe()
  catalog_ttl_s INTEGER NOT NULL DEFAULT 0, -- seconds; 0 = static catalog (host never calls sync)
  synced_at     INTEGER NOT NULL DEFAULT 0, -- unix ms of the last successful sync(); 0 = never
  sync_error    TEXT                        -- last sync failure message; NULL when the last sync succeeded or never ran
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
  timeout_ms    INTEGER,           -- D248: optional per-entry attempt timeout (ms); NULL = surface default, 0 = no deadline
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
  timeout_ms    INTEGER,           -- D248: optional per-entry attempt timeout (ms); NULL = surface default, 0 = no deadline
  PRIMARY KEY (plugin_key, kind, local_name)
);

CREATE VIRTUAL TABLE entries_fts USING fts5(
  mcp_name, name, description, tags, schema_text,
  tokenize = 'unicode61'
);
-- mapping: mcp_name = entries.mcp_name, name = entries.local_name,
-- description = entries.description, tags = entries.tags joined with spaces,
-- schema_text = entries.input_schema text. Maintained incrementally in the same transaction
-- as entries: a plugin replace/install/refresh/remove deletes only that plugin's previous
-- mcp_name set and re-inserts its current rows (D219); rebuilt in full at boot (DELETE +
-- repopulate, one transaction) (D104).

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
-- Single-step rename map (D72, D187): `routing` resolves an incoming model name once
-- (`alias(name)` else `name`), and every `models.name` is `alias(declared_name)` else
-- `declared_name`, recomputed in the same transaction on `set_alias`/`remove_alias`.
-- An alias may shadow a real model name (the alias wins; the name is no longer canonical),
-- and a row declared `alias` is renamed to `target`, so rows from different provider
-- plugins join the target's price-sorted fallback chain and requests for the alias or the
-- target use that chain. Alias changes take effect immediately (no refresh/cache);
-- `aliases_set` requires an existing canonical target that is not itself an alias key and
-- `alias != target`. Dangling aliases stay stored and resolve to `unknown_model` 404
-- (D105); `/v1/models` lists canonical `models.name` values and `?include=aliases`
-- attaches alias names to their target.

CREATE TABLE requests (
  id                TEXT PRIMARY KEY,   -- UUIDv7
  started_at        INTEGER NOT NULL,   -- unix ms
  finished_at       INTEGER NOT NULL,
  kind              TEXT NOT NULL,      -- chat|realtime|decision|audio_tts|audio_stt|embedding|image|mcp_tool
  wire_format       TEXT NOT NULL,      -- openai_chat|openai_responses|anthropic_messages|openai_realtime|openai_audio|openai_embeddings|decisions|openai_images|mcp
  model             TEXT,               -- requested name as sent (NULL for opaque tools)
  status            TEXT NOT NULL,      -- ok|error|cancelled
  http_status       INTEGER,
  latency_ms        INTEGER NOT NULL,
  tokens_in         INTEGER NOT NULL DEFAULT 0,  -- uncached input tokens (D85)
  tokens_out        INTEGER NOT NULL DEFAULT 0,
  cached_tokens_in  INTEGER NOT NULL DEFAULT 0,  -- cached input tokens (separate from tokens_in)
  cost_usd          REAL NOT NULL DEFAULT 0,
  error_code        TEXT,
  error_message     TEXT,               -- <= 200 chars, sanitized upstream/provider error text (D227); no request content unless the upstream echoes it
  attempts          INTEGER NOT NULL DEFAULT 0,
  tool_rounds       INTEGER NOT NULL DEFAULT 0,
  -- 0002_prompt_breakdown.sql (D140): estimated prompt tokens, NULL for non-chat rows
  prompt_tokens_router        INTEGER,
  prompt_tokens_merged_tools  INTEGER,
  prompt_tokens_client        INTEGER,
  -- 0003_media_output.sql (D143): media output URLs/metadata JSON array, NULL when none
  media_output                TEXT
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
```

Request-level columns aggregate the attempt rows: `requests.tokens_in`, `tokens_out`,
`cached_tokens_in` and `cost_usd` are the sums over its `request_attempts` rows;
`attempts` is the number of attempt rows; `status`, `http_status`, `error_code` and
`error_message` are the terminal outcome (D105). Upstream/provider `error_message` values are sanitized before being stored: control characters/newlines become spaces, whitespace collapses and the text is capped at 200 characters (D227); they may still carry provider-supplied error text (see `spec/security.md`). Column semantics (D109):
`request_attempts.http_status` is the `status` of a returned `provider-error` and NULL
otherwise (success, timeout, trap, protocol failure, cancel); `requests.http_status` is
the HTTP status returned to the client (101 for an upgraded realtime session; NULL for
`mcp_tool`); `error_code` is the router error `code` (the kind name, the provider's `code`
for `provider_error`, `"cancelled"` for cancelled) and NULL on success. `models.refreshed_at`
and `entries.refreshed_at` are the unix ms of the last successful describe/refresh that
wrote the row (the `plugins.described_at` value at that write); operator price edits leave
them unchanged.

**Migration 0004 (D147, D148).** `0004_dynamic_catalogs_dependencies.sql` adds the four
`plugins` columns above (`dependencies`, `catalog_ttl_s`, `synced_at`, `sync_error`),
defaulting existing rows to `'[]'` / 0 / 0 / NULL; no table is added. Nested dependency
calls reuse `request_attempts` (D148, §8). Plugin catalog snapshots are plugin-owned files
under `plugins/<slug>/data/` (JSON, written atomically by the plugin's `sync()`); they are
not in SQLite.

**Migration 0005 (D251).** `0005_analytics.sql` adds the two hourly usage rollups and the
raw covering indexes the Analytics op reads, and backfills the rollups from existing rows
in the same migration:

```sql
-- 0005_analytics.sql (D251): hourly usage rollups, maintained in the insert_request transaction
CREATE TABLE analytics_requests_hourly (
  hour              TEXT    NOT NULL,             -- 'YYYY-MM-DDTHH:00Z' (UTC hour)
  model             TEXT    NOT NULL,             -- COALESCE(requests.model, '')
  kind              TEXT    NOT NULL,
  wire_format       TEXT    NOT NULL,
  status            TEXT    NOT NULL,
  error_code        TEXT    NOT NULL,             -- COALESCE(error_code, '')
  requests          INTEGER NOT NULL,
  errors            INTEGER NOT NULL,             -- status != 'ok'
  tokens_in         INTEGER NOT NULL,
  tokens_out        INTEGER NOT NULL,
  cached_tokens_in  INTEGER NOT NULL,
  cost_nanos        INTEGER NOT NULL,             -- ROUND(cost_usd * 1e9)
  latency_ms_sum    INTEGER NOT NULL,
  latency_ms_max    INTEGER NOT NULL,
  attempts_sum      INTEGER NOT NULL,
  tool_rounds_sum   INTEGER NOT NULL,
  PRIMARY KEY (hour, model, kind, wire_format, status, error_code)
) WITHOUT ROWID, STRICT;

CREATE TABLE analytics_attempts_hourly (
  hour             TEXT    NOT NULL,
  kind             TEXT    NOT NULL,             -- model | tool | media
  plugin_id        TEXT    NOT NULL,             -- '' when NULL
  provider_model   TEXT    NOT NULL,
  entry            TEXT    NOT NULL,
  status           TEXT    NOT NULL,
  error_code       TEXT    NOT NULL,
  request_kind     TEXT    NOT NULL,             -- owning requests.kind
  attempts         INTEGER NOT NULL,
  requests         INTEGER NOT NULL,             -- once per (hour, dims) per request
  tokens_in        INTEGER NOT NULL,
  tokens_out       INTEGER NOT NULL,
  cached_tokens_in INTEGER NOT NULL,
  cost_nanos       INTEGER NOT NULL,
  latency_ms_sum   INTEGER NOT NULL,
  latency_ms_max   INTEGER NOT NULL,
  PRIMARY KEY (hour, kind, plugin_id, provider_model, entry, status, error_code, request_kind)
) WITHOUT ROWID, STRICT;

DROP INDEX IF EXISTS requests_model;
CREATE INDEX requests_analytics_model ON requests(
  model, started_at, status, kind, cost_usd, tokens_in, tokens_out, cached_tokens_in);
CREATE INDEX request_attempts_analytics_provider ON request_attempts(
  kind, plugin_id, started_at, provider_model, entry, cost_usd, tokens_in, tokens_out,
  cached_tokens_in, status, request_id);

-- one-time backfill (INSERT … SELECT … GROUP BY over requests / request_attempts)
```

Each request insert upserts one `analytics_requests_hourly` row (and one
`analytics_attempts_hourly` row per distinct attempt dimension combination of the
request) in the same transaction as the `requests` / `request_attempts` insert:
`requests = requests + 1`, sums add, `latency_ms_max = MAX(latency_ms_max, excluded)`,
`cost_nanos` accumulates `CAST(ROUND(cost_usd * 1e9) AS INTEGER)` (nano-USD, exact to 9
decimal places; `REAL` sums drift). The rollups are exact at all times (no watermark, no
refresh task). Analytics reads run on a dedicated read-only WAL reader connection
(`SQLITE_OPEN_READ_ONLY`, `PRAGMA query_only=ON`, `busy_timeout`), never the single
`Mutex<Connection>` writer; `PRAGMA optimize`/`ANALYZE` after the migration and
backfill. The writer opens with `PRAGMA journal_size_limit = 67108864` (64 MiB) and runs
`PRAGMA wal_checkpoint(TRUNCATE)` best-effort after a catalog-ingest commit so the WAL
stays bounded under 5,000-entry reloads (D298).

Retention: `[telemetry] retention_days = 30` (0 = keep forever); delete `requests` older
than the window (attempts cascade) at boot and every 24 h (D68). The rollups do not
cascade: they are pruned independently by `[telemetry] analytics_retention_days = 400`
(0 = keep forever) — `DELETE FROM analytics_*_hourly WHERE hour < <cutoff>` (D251).
Raw-only features (percentiles, sub-hour detail) are limited to the raw window.

**Migration 0006 (D248).** `0006_timeout_ms.sql` adds the nullable `timeout_ms INTEGER`
column to `models` and `entries` (`ALTER TABLE … ADD COLUMN timeout_ms INTEGER`): `NULL`
uses the surface's global timeout key, `> 0` is the entry's attempt deadline (capped by
`total_ms` and 30 days), `0` = no deadline (D248). No backfill.

**Migration 0007 (D261).** `0007_registries.sql` adds the plugin registries table and
links an installed plugin to the registry it came from:

```sql
CREATE TABLE registries (
  id              TEXT PRIMARY KEY,
  kind            TEXT NOT NULL,            -- 'default' | 'custom'
  state           TEXT NOT NULL,            -- 'active' | 'removed'
  repo            TEXT NOT NULL,            -- owner/repo
  index_json      TEXT,
  etag            TEXT,
  index_sha256    TEXT,
  plugin_count    INTEGER NOT NULL DEFAULT 0,
  synced_at       INTEGER NOT NULL DEFAULT 0,
  last_checked_at INTEGER NOT NULL DEFAULT 0,
  sync_error      TEXT,
  added_at        INTEGER NOT NULL,
  updated_at      INTEGER NOT NULL
);
ALTER TABLE plugins ADD COLUMN registry_id TEXT;
```

The default registry `github:aimlapi/atomic-router-plugins` is seeded at boot (a removed
default row stays removed and is not re-seeded); `[registries] default[0]` is the default
for `registry:<id>`.

**Migration 0008 (D265, D266).** `0008_plugin_updates.sql` caches update candidates, the
check schedule and the GitHub fallback tag table:

```sql
CREATE TABLE plugin_updates (
  plugin_key         TEXT PRIMARY KEY REFERENCES plugins(plugin_key) ON DELETE CASCADE,
  available_version  TEXT NOT NULL,
  source             TEXT NOT NULL,
  contract           TEXT,
  sha256             TEXT,
  compatible         INTEGER NOT NULL,
  incompatibility    TEXT,
  requires_router    TEXT,
  origin             TEXT NOT NULL,
  registry           TEXT,
  checked_at         INTEGER NOT NULL,
  last_error         TEXT
);
CREATE TABLE plugin_update_meta (
  id              INTEGER PRIMARY KEY CHECK (id = 1),
  checked_at      INTEGER,
  last_success_at INTEGER,
  failures        INTEGER NOT NULL DEFAULT 0,
  next_check_at   INTEGER,
  last_error      TEXT
);
CREATE TABLE plugin_source_tags (
  org        TEXT NOT NULL,
  repo       TEXT NOT NULL,
  tag        TEXT NOT NULL,
  checked_at INTEGER NOT NULL,
  PRIMARY KEY (org, repo)
);
```

`plugin_updates` holds one row per plugin with an offered newer version
(`compatible` = contract equal to the host contract and `min_router_version <= current`;
`incompatibility` names the reason); `plugin_update_meta` is the singleton check schedule
and offline backoff (`failures`, `next_check_at`); `plugin_source_tags` caches the last
seen `/releases/latest` tag per `github:<org>/<repo>` so one check makes at most one
request per repo.

**Migration 0009 (D271, D280).** `0009_oauth.sql` adds the host-managed OAuth tables:

```sql
CREATE TABLE oauth_grants (
  plugin_key             TEXT NOT NULL REFERENCES plugins(plugin_key) ON DELETE CASCADE,
  name                   TEXT NOT NULL,
  issuer                 TEXT,
  token_endpoint         TEXT NOT NULL,
  revocation_endpoint    TEXT,
  registration_endpoint  TEXT,
  client_id              TEXT NOT NULL,
  client_secret          TEXT,
  redirect_uri           TEXT NOT NULL,
  resource               TEXT,
  scope                  TEXT,
  token_type             TEXT NOT NULL DEFAULT 'Bearer',
  access_token           TEXT,
  refresh_token          TEXT,
  expires_at             INTEGER,
  status                 TEXT NOT NULL,
  connected_at           INTEGER NOT NULL,
  updated_at             INTEGER NOT NULL,
  last_error             TEXT,
  PRIMARY KEY (plugin_key, name)
);
CREATE TABLE oauth_flows (
  flow_id             TEXT PRIMARY KEY,
  plugin_key          TEXT NOT NULL REFERENCES plugins(plugin_key) ON DELETE CASCADE,
  name                TEXT NOT NULL,
  flow                TEXT NOT NULL,
  state               TEXT,
  code_verifier       TEXT,
  redirect_uri        TEXT,
  authorization_url   TEXT,
  issuer              TEXT,
  token_endpoint      TEXT NOT NULL,
  revocation_endpoint TEXT,
  client_id           TEXT NOT NULL,
  client_secret       TEXT,
  resource            TEXT,
  scope               TEXT,
  device_code         TEXT,
  user_code           TEXT,
  verification_uri    TEXT,
  interval_s          INTEGER,
  created_at          INTEGER NOT NULL,
  expires_at          INTEGER NOT NULL,
  status              TEXT NOT NULL,
  next_poll_at        INTEGER,
  error               TEXT
);
CREATE UNIQUE INDEX oauth_flows_state ON oauth_flows(state) WHERE state IS NOT NULL;
CREATE TABLE oauth_configs (
  plugin_key TEXT PRIMARY KEY REFERENCES plugins(plugin_key) ON DELETE CASCADE,
  oauth_json TEXT NOT NULL,
  updated_at INTEGER NOT NULL
);
```

`oauth_grants`: one row per `(plugin_key, name)` with the client registration, tokens,
expiry, scope and status (`connected` | `needs_reauth`). `oauth_flows`: one pending
authorization (`authorization_code` | `device_code` | `client_credentials`) with its
`state` (unique partial index `oauth_flows_state`), PKCE `code_verifier`, endpoints,
`authorization_url` (device flows store `verification_uri_complete` there), device code
fields and expiry; status `pending|connected|failed|expired`. `oauth_configs` remembers
the plugin's descriptor `oauth` JSON so the manager can start flows without re-describing
the wasm (D280); `oauth/start` keeps it fresh from the persisted descriptor snapshot
(`plugins.descriptor_json`, D300, D335). Grants and flows cascade on plugin removal; flows
older than 1 h are pruned at boot and on start; a new start deletes prior pending flows
for `(plugin_key, name)`.

**Migration 0010 (D268).** `0010_descriptor_snapshot.sql` adds the persisted descriptor
snapshot and the due-sync index:

```sql
ALTER TABLE plugins ADD COLUMN descriptor_hash TEXT NOT NULL DEFAULT '';
ALTER TABLE plugins ADD COLUMN descriptor_json TEXT;
CREATE INDEX IF NOT EXISTS plugins_due_sync ON plugins(status, catalog_ttl_s, synced_at);
```

The snapshot is trusted on boot when its canonical hash equals `descriptor_hash`, the
module file sha256 equals `plugins.sha256` and the contract equals the host contract; boot
then restores the catalog without compiling wasm.

**Migration 0011 (D298).** `0011_fts_meta.sql` adds a small key/value `meta` table and
seeds `fts_schema_version = 1`:

```sql
CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
INSERT OR IGNORE INTO meta (key, value) VALUES ('fts_schema_version', '1');
```

Boot rebuilds `entries_fts` only when `meta.fts_schema_version` differs from the writer's
version or the FTS row count differs from `entries` (writers bump the version on an FTS
schema change). The admin descriptor view rebuilt from catalog rows carries each model
and entry `timeout_ms` (number or `null`) and the unchanged-snapshot fast path re-writes
the catalog when the stored row counts or `timeout_ms` columns differ from the descriptor
(D297, D298). `PRAGMA user_version` is **12** after migration 0012 (per-asset `plugin_source_tags`, D344).

## 2. Boot config (`config.toml`)

TOML, read once at start: `~/.atomic-router/config.toml`, overridable with the global
`--config <path>` flag (besides `--version`, the `rotate-admin-token` and `connect`
subcommands and the `service install|uninstall|status|start|stop|restart` subcommands, D136,
D152, D182, D192) (D45, D71, D82). The default contents live in the repo at
`config/default.toml`, embedded in the binary and written on first boot if the file is
absent. It is the only configuration **file**; all other configuration is in the database
(D24). Keys absent take the default shown; unknown keys, bad TOML or bad values fail boot
with a message naming the key (D82, D101). The global `--data-addr`, `--mcp-addr` and
`--admin-addr` (`host:port`) flags override `[listen]` for one run in memory (not written
back to `config.toml`), validated with the same rules as `[listen]`; errors name the flag
(D180). `--help` documents config discovery, the listeners (port `0` = OS-assigned,
busy-port fallback), the readiness line, `--version`, `rotate-admin-token`, `connect` and
the `service` subcommands with examples (D181).

**Validation (D101, D247, D248, D251).** Every key is type-checked; a value is invalid
when: a timeout is negative or above its ceiling (30 days: `2_592_000_000` ms, or
`2_592_000` for the `_s` keys; `0` disables a timeout, D248), `keepalive_ms` is neither 0
nor in `1000..=300000`, or `cpu_budget_ms` is <= 0; `[update] channel` is outside
`"stable"`/`"prerelease"`, `repo` is not `owner/name`, `check_interval_s` is neither 0
nor in `3600..=604800`, `drain_timeout_s` is outside `0..=120`, or `minisign_pubkey` is
non-empty and not an Ed25519 minisign public key (optional `untrusted comment:` line +
56-char base64 `RW…`, D247); `[telemetry] retention_days < 0` or `analytics_retention_days < 0` (D251; the usage
telemetry keys are planned, see §2 planned subsection, D255);
`max_instances < 1`; `max_realtime_sessions` is outside
`1..=max_instances`; `body_limit_bytes`, `max_plugin_bytes`, `telemetry_queue`, `memory_mib`
or `tool_rounds` < 1; `refresh_min_interval_ms < 0` or `retention_days < 0`; `[system_prompt]
enabled` is not a boolean, `text` is non-empty but all whitespace, or `mcp_url` is non-empty
and not an `http://`/`https://` URL with a non-empty host and no whitespace (D129); a
`[listen]` value (or its `--data-addr`/`--mcp-addr`/`--admin-addr` override) is not
`host:port` (non-empty host, port 0..=65535; two listeners may not share a non-zero
address); `[database] path` is empty; `[paths] managed_dir` is neither
absolute nor `~`-rooted; `[plugins] default` is not an array of plugin-id strings;
`[limits] rate_limit_rpm` < 0; `[limits] budget_usd` negative or non-finite, or
`budget_period` outside `"day"`/`"month"`/`"total"` (D141); `[limits] catalog_check_interval_s` < 0
(D147); `[limits] wasm_bytes_cache_mib`/`component_cache_max`/`component_cache_bytes_mib`/
`precompiled_cache_mib` < 0, `descriptor_sweep_interval_s` neither `0` nor `30..=86400`,
or `catalog_sync_concurrency` outside `1..=64` (D268, D269); `[registries] default` is not
an array of valid registry ids (`owner/repo`, `github:owner/repo` or a GitHub URL) or
`sync_interval_s` is neither `0` nor `3600..=604800` (D261); `[timeouts] registry_sync_ms`
outside `1000..=120000` (D261); `[update] plugin_check_interval_s` is neither `0` nor
`3600..=604800` (D265); `[oauth] flow_timeout_s` outside `60..=3600`, `refresh_skew_s`
outside `0..=600`, or `redirect_uri` set but not `https://` or loopback `http://` (D271); `[tools] merge` outside `"all"`/`"matching"`/`"off"` (D140) or `[tools] merge_max`
outside `0..=1024` (D147); an `[mcp] allowed_hosts` entry is not `host`/`host:port`
(IPv6 bracketed, no scheme/path); an `[auth] data_tokens` entry is shorter than 8 ASCII
graphic characters or contains whitespace; `[mcp] require_token = true` with an empty
`[auth] data_tokens` (D211); or a `[cors] allowed_origins` entry is neither
`"*"` nor an `http://`/`https://` origin without a path (D135, D136).

```toml
[listen]
data  = "127.0.0.1:8787"   # standardized APIs (D76); port 0 = OS-assigned
mcp   = "127.0.0.1:8788"   # MCP Streamable HTTP, endpoint /mcp
admin = "127.0.0.1:8789"   # REST under /api/v1/admin + admin UI (D131, D132)

[database]
path = "~/.atomic-router/router.sqlite3"

[paths]
managed_dir = "~/.atomic-router"

[plugins]
default = [                # plugin ids installed at boot when missing (D43, D77, D152, D249); GitHub or registry ids
  "github:aimlapi/atomic-router:v0.5.0:atomic_router_provider_aimlapi.wasm",   # the only default plugin (D249)
]

[registries]               # plugin registries (D261)
default = ["github:aimlapi/atomic-router-plugins"]  # boot-seeded; [0] is the default for registry:<id>
sync_interval_s = 21600    # index re-check period; 0 = manual only; 3600..=604800

[timeouts]                 # ms unless suffixed _s; 0 = disabled; max 30 days (D59, D82, D248) — scope table below
keepalive_ms    = 15000    # streaming keepalive cadence, 0 = off; 0 or 1000..=300000
first_event_ms  = 2700000  # 45 min: per attempt, invoke start -> first content/state frame (keepalives do not count)
idle_ms         = 2700000  # 45 min: after content commit, max gap between content/state frames
nonstream_ms    = 1200000  # 20 min: whole attempt for stream=false (15 min work + 5 min margin)
total_ms        = 0        # 0 = unlimited; if > 0 caps all rounds, attempts, pool wait and tool time
tool_run_ms     = 60000    # global default; a descriptor entry timeout_ms overrides (e.g. 604800000 = 7 days)
media_ms        = 300000   # global default; a descriptor entry timeout_ms overrides (e.g. 86400000 = 24 h)
decision_ms     = 30000
audio_ms        = 300000
embedding_ms    = 30000
realtime_idle_s = 300
realtime_max_s  = 3600
describe_ms     = 30000    # one describe() call; CPU tick budget = max(cpu_budget_ms, describe_ms) (D297)
install_ms      = 30000
sync_ms         = 2700000  # one sync() call of a dynamic catalog (45 min, D147, D297); CPU tick budget likewise
registry_sync_ms = 15000   # one plugin registry index fetch; 1000..=120000 (D261)
connect_ms      = 10000    # host http-fetch connect timeout, 0 = off
allow_request_override = false  # true = honour x-atomic-router-{timeout,first-event,idle,keepalive}-ms headers

[limits]                   # (D59, D61, D68, D77, D82)
max_instances           = 64
max_realtime_sessions   = 16
body_limit_bytes        = 10485760
max_plugin_bytes        = 67108864
telemetry_queue         = 1024
tool_rounds             = 5
cpu_budget_ms           = 120000  # D297 (describe/sync arm max(cpu_budget_ms, op deadline))
memory_mib              = 512     # D297
refresh_min_interval_ms = 10000
catalog_check_interval_s = 60   # background sync loop period (D147); 0 = loop disabled
rate_limit_rpm          = 0   # 0 = unlimited; per presented token, fixed 60 s window (D136)
budget_usd              = 0.0 # 0 = unlimited; spend cap in USD per budget_period (D141)
budget_period           = "month" # "day" | "month" (UTC calendar) | "total" (all retained records) (D141)
wasm_bytes_cache_mib     = 128   # LRU byte cap on cached module.wasm bytes; 0 = unlimited (D267, D269)
component_cache_max      = 128   # LRU count cap on compiled components; 0 = unlimited (D267, D269)
component_cache_bytes_mib = 256  # LRU byte cap on compiled component size_bytes; 0 = unlimited (D267, D269)
precompiled_cache        = true  # Wasmtime on-disk cache under <managed_dir>/cache/wasmtime (D267)
precompiled_cache_mib    = 512   # on-disk cache soft limit MiB; 0 = disabled (D269)
descriptor_sweep_interval_s = 300 # background descriptor sweep period; 0 = off; 30..=86400 (D268)
catalog_sync_concurrency = 4     # max concurrent background sync()/descriptor sweeps; 1..=64 (D268)
wasm_pooling             = false # Wasmtime pooling allocator; off until the N=1000 benchmark wins (D269)

[tools]                    # catalog entry merge into chat `tools` (D88, D140, D147)
merge = "matching"         # "matching" (default) | "all" | "off"
merge_max = 32             # max catalog entries merged after filtering (0 = uncapped; D147, D205)

[telemetry]                # request records + analytics rollups (D248, D251); usage telemetry is design-only (D255)
retention_days           = 30   # raw request records in SQLite; 0 = keep forever
analytics_retention_days = 400    # hourly usage rollups for the Analytics op; 0 = keep forever (D251)

[update]                   # self-update from GitHub releases (D247)
enabled          = true               # false = no background checks, no manual check, no downloads
check_interval_s = 86400              # background check period, 0 = manual only; 3600..=604800
plugin_check_interval_s = 21600       # plugin update check period, 0 = manual only; 3600..=604800 (D265)
channel          = "stable"           # "stable" | "prerelease"
repo             = "aimlapi/atomic-router"  # owner/name; private forks use this + ATOMIC_ROUTER_GITHUB_TOKEN
update_plugins   = true               # refresh installed plugins pinned to this repo's old release tag (e.g. pre-0.3.0-contract wasms) from the new tag after a binary update (D247, D257)
drain_timeout_s  = 10                 # graceful drain before an update restart, 0..=120
minisign_pubkey  = ""                 # "" = built-in official Ed25519 minisign public key; fork override
# env overrides: ATOMIC_ROUTER_GITHUB_TOKEN (private repos/forks; sent only to GitHub origins),
# ATOMIC_ROUTER_GITHUB_BASE_URL (default https://github.com), ATOMIC_ROUTER_GITHUB_API_BASE_URL
# (default https://api.github.com; prerelease REST list) — the last two are test seams.

[system_prompt]            # prepend the router instruction as the first system message (D129)
enabled = true             # false = inject nothing
text    = ""               # "" = built-in default mentioning mcp_url
mcp_url = ""               # "" = derived from the bound [listen].mcp listener

[mcp]                      # MCP plane hardening (D135, D136, D211)
reveal_secrets = false     # false = admin_settings_list reveal=true over MCP stays masked unless the request carries the admin bearer token
allowed_hosts  = []        # extra Host authorities accepted by /mcp (host or host:port); loopback, the bound host and (wildcard binds) any IP literal are always allowed
require_token  = false     # true = every /mcp request (initialize included) needs Authorization: Bearer <token> or x-api-key: <token> matching one of [auth] data_tokens; requires non-empty data_tokens

[auth]                     # opt-in data-plane auth (D136)
data_tokens = []           # [] = any key or none (D15); non-empty = Authorization: Bearer <token> or x-api-key: <token> must match one entry (>= 8 ASCII graphic chars)

[cors]                     # opt-in data-plane CORS (D136)
allowed_origins = []       # [] = no CORS headers (OPTIONS stays 405); entries: "*" or scheme://host[:port]

[oauth]                    # host-managed OAuth for plugins (D271, D272)
open_browser   = true      # false or env ATOMIC_ROUTER_NO_BROWSER=1: never launch a browser
flow_timeout_s = 600       # pending authorization-code flow lifetime, 60..=3600
refresh_skew_s = 60        # refresh when expires_at - now <= skew, 0..=600
redirect_uri   = ""        # "" = http://127.0.0.1:<bound admin port>/oauth/callback
```

**MCP Host allowlist (D135).** The MCP plane validates the `Host` header (rmcp's built-in
loopback-only check is replaced by the router middleware): loopback (`localhost`,
`127.0.0.1`, `::1`) is always allowed; a specific `[listen].mcp` bind IP or non-IP
hostname is allowed; a wildcard bind (`0.0.0.0` / `::`) additionally accepts any IP-literal
`Host`; `[mcp] allowed_hosts` entries (`host` or `host:port`) are allowed. Anything else
is `403 Forbidden: Host header is not allowed` (missing `Host` 400). The effective allowlist
is logged at boot (`mcp Host allowlist`; wildcard shown as `<any-ip-literal>`).

**MCP token auth (D211).** With `[mcp] require_token = true` (`[auth] data_tokens` must be
non-empty), every `/mcp` request — `initialize` included, POST and GET, `/mcp/` treated
the same — must carry `Authorization: Bearer <token>` or `x-api-key: <token>` matching one
of `[auth] data_tokens` (constant-time), else 401 `unauthorized` in the OpenAI data-plane
envelope. Middleware order is Host allowlist (403) → token (401) → method (`GET` 405) →
body; `GET /healthz` and `GET /readyz` on the MCP listener stay unauthenticated. With
`require_token = false` the MCP plane stays any-key (D15, D79).

**Opt-in data-plane hardening (D136).** `[auth] data_tokens` non-empty requires
`Authorization: Bearer <token>` or `x-api-key: <token>` matching an entry (constant-time)
on every data-plane route except `/healthz` and `/readyz`; missing/wrong → 401
`unauthorized` in the OpenAI envelope. `[limits] rate_limit_rpm > 0` enforces a fixed
60-second window per presented token (`"anonymous"` when auth is off) → 429 `rate_limited`
with `details.limit = "rate_limit_rpm"`, `code`/`type = "rate_limited"` and a `Retry-After`
header in whole seconds until the next window (D203). `[cors] allowed_origins` non-empty adds
`Access-Control-Allow-Origin` (`*` or the matching origin) and `Vary: Origin` on responses
and answers `OPTIONS` with 204 and allow-methods/headers before auth; default empty means
no CORS headers and `OPTIONS` 405 on a known path. The same `[limits] rate_limit_rpm`
fixed-window limit (per presented bearer/x-api-key token, `"anonymous"` when absent; 429
JSON-RPC envelope + `Retry-After`) and `[cors] allowed_origins` handling (preflight
`OPTIONS` answered before auth, CORS headers on `/mcp` responses) apply to `/mcp` (D226).

**System-prompt injection (D129).** With `[system_prompt] enabled = true` (the default),
`ingress` prepends a short instruction as the first `role: system` message of every
normalized chat request (all three chat routes, stream and non-stream, and every tool-loop
round), before any client-provided system/developer message. The effective MCP URL is
`mcp_url` when set, else `http://<host>:<port>/mcp` from the bound `[listen].mcp` listener —
wildcard hosts map to loopback (`0.0.0.0` → `127.0.0.1`, `::` → `[::1]`) and port `0` uses
the OS-assigned port. `text` (when non-blank) replaces the built-in default, which names
the MCP URL, the `atomic-router` skill (`skill://router/atomic-router/SKILL.md`) and
`search_tool`. Injection is idempotent: if the first message is already a system message
whose text starts with the instruction, no second copy is added. Other surfaces (decisions,
embeddings, audio, realtime) have no system prompt and are untouched.

**Catalog tool merge (D88, D140, D147).** `[tools] merge` selects what `ingress` adds to
the normalized chat `tools` array after decoding and system-prompt injection: `matching`
(default since D147) merges only entries whose keywords — any manifest `tag` or a word
(≥ 2 chars, not a stopword) of the plugin-local manifest `name` — equal a case-insensitive
whole word of the client semantic message text (message `content`/`text`/`result`/`name`
and tool-call `arguments`/`input` string values only; structural fields like
`role`/`type`/`id`/media types/URLs, non-message fields and the injected instruction are
excluded, D142), ignoring 1–2 character words and English stopwords in the request
(`with`, `from`, `exactly`, `please`, …; D205), or that word plus a simple plural `s`;
`all` merges every catalog entry whose `mcp_name` is not client-declared; `off` adds none
(a request with no client tools sends no `tools` field). In every mode the merged catalog
entries are capped at `[tools] merge_max = 32` (default, D205; 0 = uncapped; validation
`0..=1024`), keeping the first `merge_max` entries in `mcp_name` ascending order. The
merge runs once in `prepare`, shared by all tool-loop rounds and all three chat wire
formats, and the number added is returned in `X-Atomic-Router-Merged-Tools`. Client-declared
tools are never altered and shadow a same-name catalog entry. With monid's ~5,300 entries,
`all` uncapped would merge megabytes; `matching` + 32 keeps an ordinary agent prompt to a
handful of entries (0 for pure stopword prompts) and `prompt_breakdown.merged_tools`
reports the capped merge.

**Dynamic catalog sync (D147, D184, D185).** A plugin declares `catalog_ttl_s` (0 = static)
and implements `sync()` (provider-contract.md). The host treats a plugin with a required
setting that has neither an operator value nor a default as **not syncable**: `sync()` is
not called (it would be a no-op), `synced_at` is left unchanged (still due, 0 after
install), `sync_error` is cleared, and `Plugin.missing_settings` lists those settings. The
install path therefore keeps keyless default installs fast and offline and leaves the
plugin due. Host triggers: (1) after a successful `install()` hook when `catalog_ttl_s > 0`
— the install returns after the hook/describe (D216): it writes `synced_at = 0` and wakes
the background loop, which runs `sync()` → `describe()` → re-ingest; a sync failure or
timeout keeps the pre-sync catalog, sets `plugins.sync_error`, and leaves the plugin
`active`; (2) `admin_plugins_refresh` — the explicit blocking sync-now path: describe, then for
`catalog_ttl_s > 0` and a syncable plugin sync + describe + re-ingest; a missing required
setting returns 200 `Plugin` with `synced_at` unchanged and no `sync_error`; sync failure
keeps the catalog, sets `sync_error`, returns 200 `Plugin` (`status = active`); (3) the
background `catalog_sync_loop` (composition root, first pass right after the readiness
line, then every `[limits] catalog_check_interval_s = 60`, 0 disables the loop and the
wake): for each active plugin with `catalog_ttl_s > 0` and
`now - synced_at >= catalog_ttl_s * 1000`, single flight, `sync()` → `describe()` →
ingest, warnings on failure; success sets `synced_at = now` and clears `sync_error`. A
setting change through `admin_settings_set` on a plugin with `catalog_ttl_s > 0` sets
`synced_at = 0` and wakes the loop immediately (`Notify`) so the new configuration syncs
without waiting for the tick (D155, D185); the call returns before the sync runs and the
sync is bounded by `sync_ms`. If a setting changes while a `sync()` is in flight, that
sync applies its descriptor with `synced_at = 0` so the next pass re-syncs the new
configuration (D185). Boot describe and lazy lookup-miss refresh read the snapshot only
(no sync).

**Spend budget (D141, D215).** With `[limits] budget_usd > 0`, every billable data-plane
request (chat, embeddings, audio, decisions, images, realtime; not `/v1/models`,
`/healthz`, `/readyz`) **and catalog `tools/call` over MCP** (tool/media entries; admin
ops and `search_tool` are free)
first checks the sum of `requests.cost_usd` with `started_at >=` the start of the current
`budget_period` window (`day`/`month`: UTC calendar boundary; `total`: since epoch). When
`spent >= budget_usd`, `ingress` returns 429 `budget_exceeded` before any upstream call and
records a 0-attempt error request row (`http_status = 429`, `error_code = budget_exceeded`).
The request's `model` is validated first (D203): an unknown or malformed model is its
404 `unknown_model` / 400 `invalid_request` even over budget, and no budget row is written
for that rejection.
The spend sum adds telemetry-queued cost not yet persisted (`Telemetry::pending_cost_usd`,
D142) to the SQLite sum so sequential requests cannot race the async writer; concurrent
in-flight requests are not reserved, so spend may overshoot by at most their cost. The admin records list response carries `budget` and `/metrics` exposes
`atomic_router_budget_usd`, `atomic_router_budget_spent_usd` and (when a cap is set)
`atomic_router_budget_remaining_usd`, all labelled `budget_period`. Over MCP, a rejected
catalog `tools/call` returns a tool error with `code = budget_exceeded` and the same
details (`limit`, `budget_usd`, `spent_usd`, `remaining_usd`, `period`) before the plugin is
invoked, and records an `McpTool` error row with zero attempts (D215). Priced entries are
accounted by their recorded cost (`price`/`sort_price`); an entry with no positive-rate rule
is zero-priced and always runs, even over the cap (D245); an entry with no matching price
rule costs 0.

**Planned — anonymous usage telemetry (not implemented in v0.5.0, D255).** v0.5.0 sends
**nothing**: no telemetry crate, no state file, no background task, no admin ops, no CLI
`telemetry …` subcommand and none of the usage keys below exist in `config/default.toml`
or `TelemetryConfig` (a config with them fails boot as unknown keys today). This
subsection is the reserved contract for a later release (D255; D250's neutral envelope,
allowlist and ethics; `docs/privacy.md`).

*Reserved `[telemetry]` keys* (absent in v0.5.0; added when the client lands):
`enabled = true` (kill switches `DO_NOT_TRACK=1`, `ATOMIC_ROUTER_NO_TELEMETRY=1`,
`enabled = false`), `endpoint = "https://api.aimlapi.com/v1/oss/telemetry"` (first-party
collector; fallback Worker `https://telemetry.aimlapi.com/v1/ping`), `key = ""` (public
write token `arw_…`, not a secret; empty key with no baked default = inactive),
`format = "json"` (`json` default for the first-party collector; `otlp-json`,
`posthog-v1`, `posthog-legacy` are future serializers), `interval_s = 86400` (`0` =
disabled; a non-zero value below 3600 is honoured as 3600), `timeout_s = 10`. Env
overrides `ATOMIC_ROUTER_TELEMETRY_ENDPOINT`, `ATOMIC_ROUTER_TELEMETRY_KEY`,
`ATOMIC_ROUTER_TELEMETRY_FORMAT`. Planned validation: `format` outside
`"json"`/`"otlp-json"`/`"posthog-v1"`/`"posthog-legacy"`, `endpoint` non-empty and not an
`http://`/`https://` URL, `key` containing whitespace/control characters, `interval_s`
outside `0..=604800`, `timeout_s` outside `1..=120`. Planned state:
`<managed_dir>/telemetry.json` (0600) `{schema, install_id (UUIDv4), created_at,
notice_shown, last_attempt_at, last_ok_at, last_status, pending}`; a pending snapshot is
kept at most 7 days. Planned background task: first snapshot 5 min after boot when the
install is older than 24 h (or first run), then every `interval_s` ± 10 %; own tokio task,
never blocks boot or requests. Planned CLI: `atomic-router telemetry status|preview|send
[--dry-run]|off|on|rotate-id|reset`.

*Planned payload.* `atomic_router.usage/1`, event `atomic_router.daily` — one flat
neutral document per install per 24 h (the source of truth for every serializer):

```json
{
  "schema": "atomic_router.usage/1",
  "event": "atomic_router.daily",
  "snapshot_at": "2026-12-27T09:15:00Z",
  "install_id": "<uuid v4>",
  "app_version": "0.5.0",
  "os": "macos", "os_major": "26", "arch": "aarch64",
  "run_mode": "service",
  "ci": false,
  "install_age_days": 12, "window_h": 24, "uptime_h": 23,
  "requests": 143, "requests_ok": 138, "requests_error": 5,
  "requests_by_kind": { "chat": 120, "embedding": 3, "mcp_tool": 20 },
  "errors_by_code": { "timeout": 3, "upstream_http_429": 2 },
  "attempts": 150,
  "plugins_installed": 8, "plugins_used": 2, "providers_configured": 2,
  "surfaces": { "data": true, "mcp": true, "admin_rest": true, "admin_ui": true },
  "features": { "tools_merge": true, "budget": false, "realtime": false, "mcp_admin": true, "skills": 3 },
  "records": 4120
}
```

(`run_mode` is `service | foreground | cli`; `errors_by_code` keeps the top 8 codes by count, then `"other"`.)
Allowlist only; every counter is for the last window (`requests` by `kind`, `status`,
`error_code`; `records` = retained rows; `plugins_used` = distinct `plugin_id` in
`request_attempts` in the window; `window_h` = hours since install on a first snapshot,
capped at 24); zero counters are omitted; deterministic key order; no prompt, key, model
name, plugin slug, provider slug, endpoint URL or user identity is sent; the serialized
document is hard-capped at 2 KiB client-side (lowest-priority buckets dropped in a fixed
order: `errors_by_code` extras → `requests_by_kind` extras → `features` → `surfaces`) and
8 KiB at the server. Planned wire formats (`[telemetry] format`):

- `json` (default, first-party): `POST <endpoint>` (`https://api.aimlapi.com/v1/oss/telemetry`;
  fallback `https://telemetry.aimlapi.com/v1/ping`) with `Content-Type:
  application/json`, `User-Agent: atomic-router/<version>`, `Authorization: Bearer
  <public write token>` when a key is set, `X-Atomic-Router-Event-Id: <uuidv7>`; body is
  the neutral document verbatim; reply `202` empty body (401 wrong token, 413 > 8 KiB body,
  429 rate-limited); the server ignores unknown fields, dedupes Event-Id for 24 h, hashes
  or discards the source IP and retains 400 days; any 3xx (Cloudflare Access login page)
  → failure `access_interstitial` (follow at most once).
- `otlp-json` (future, SigNoz): `POST <endpoint>` (e.g.
  `https://signoz.aimlapi.com/otlp/v1/logs`), `Content-Type: application/json`,
  `signoz-ingestion-key: <key>` when a key is set; body `{"resourceLogs": [{"resource":
  {"attributes": [service.name = "atomic-router", service.version = <version>,
  deployment.environment = "oss"]}, "scopeLogs": [{"logRecords": [{"timeUnixNano":
  <snapshot ns>, "body": {"stringValue": "atomic_router.daily"}, "attributes":
  [<flattened fields + install_id as string/int/bool KeyValue>]}]}]}]}`.
- `posthog-v1` (future, PostHog EU): `POST <endpoint>`
  (`https://eu.i.posthog.com/i/v1/analytics/events`), headers `Authorization: Bearer
  <key>`, `Content-Type: application/json`, `User-Agent: atomic-router/<version>`,
  `PostHog-Sdk-Info: atomic-router/<version>`, `PostHog-Request-Id: <uuid4>`,
  `PostHog-Attempt: 1`, `PostHog-Request-Timestamp: <RFC 3339>`; body `{"created_at":
  "<now>", "batch": [{"event": "atomic_router.daily", "uuid": "<uuid4>", "distinct_id":
  "<install_id>", "timestamp": "<snapshot time>", "options": {"process_person_profile":
  false}, "properties": {…}}]}`; 200 sent.
- `posthog-legacy` (future, self-hosted PostHog older than 2026-10-21): the same event as
  `POST <endpoint>/batch/` body `{"api_key": "<key>", "batch": [{"event",
  "distinct_id", "timestamp", "properties": {…}}]}`.

Planned scheduling/failure rules: one snapshot per install per 24 h ± 10 % jitter; one
in-flight; `timeout_s = 10`; at most 2 attempts a day (one retry after 5 s); 2xx = ok;
408/429/5xx keep the single pending snapshot (≤ 7 days, newer replaces older); other 4xx
dropped; response body ignored (status only); DNS/TLS/proxy error silent; 5 consecutive
failed days → at most weekly; `endpoint = ""` and no baked default → inactive (no state
file, no timer, no notice); opt-out clears `pending` immediately. Notice before the first
send: stderr at first boot, `install.sh`, README, `docs/privacy.md`. Later switch path is
config-only: `format = "otlp-json"` → SigNoz (Cloudflare Access bypass for `/otlp/*` +
gateway ingestion key) or `format = "posthog-v1"` → PostHog EU.

**Timeout scope** (D82, D248). Every key is milliseconds unless suffixed `_s`; `0`
disables a deadline; the ceiling is 30 days.

| key | scope |
| --- | --- |
| `keepalive_ms` | chat streaming (all three formats), after headers: max gap between downstream frames → write the format's keepalive frame (not a failure, not a commit; default 15 s; 0 = off) |
| `first_event_ms` | chat streaming: one attempt, invoke start → first content/state frame (a keepalive, upstream ping/comment or empty delta does not satisfy it); realtime session open: invoke call → first server event (includes pool-queue wait, D100) |
| `nonstream_ms` | chat `stream=false` (all three formats): the whole attempt, invoke start → complete response |
| `idle_ms` | chat after content commit: max gap between content/state frames → in-protocol error (keepalives do not reset it) |
| `total_ms` | every non-realtime logical request: all rounds, attempts, pool-queue wait and tool time, only if > 0 (0 = unlimited, the default); expiry → `timeout` 504 before commit, in-protocol error after |
| `connect_ms` | host `http-fetch` connect (connect start → TCP/TLS ready) for every upstream call |
| `decision_ms`, `embedding_ms`, `audio_ms` | the whole attempt of that complete-only surface |
| `tool_run_ms`, `media_ms` | global default for the whole opaque attempt of `surface = tool` / `media`; a descriptor entry `timeout_ms` overrides per entry (D248) |
| `realtime_idle_s`, `realtime_max_s` | realtime after open: max gap between events / total session |
| `describe_ms`, `install_ms`, `sync_ms` | `describe_ms`: one `describe()` call. `install_ms`: one install operation — the GitHub asset fetch (if any) plus the `install()` hook call, one shared budget (D99, D109). `sync_ms`: one `sync()` call of a dynamic catalog, separate from `install_ms` (D147) |

**Streaming keepalive and commit points (D248).** A streaming chat request returns its
`200` and SSE headers as soon as the request is validated and the attempt loop starts
(`Content-Type: text/event-stream`, `Cache-Control: no-cache`, `X-Accel-Buffering: no`,
no `Content-Length`). Two booleans: **wire commit** (`headers_sent`) and **content
commit** (`content_committed`, the first real content/state frame queued; only then can
no failover happen, `idle_ms` runs, and later failures are in-protocol errors). While a
stream is open between real frames — before the first content frame, between deltas,
between tool rounds — the router writes a keepalive every `keepalive_ms`, reset after
every real frame and stopped at the terminal frame (`[DONE]`, `message_stop`,
`response.completed`). Keepalive bytes per wire format:

| wire format | keepalive frame |
| --- | --- |
| OpenAI Chat Completions | `: keepalive\n\n` (SSE comment) |
| OpenAI Responses | `event: keepalive\ndata: {"type":"keepalive"}\n\n` |
| Anthropic Messages | `event: ping\ndata: {"type":"ping"}\n\n` |

A keepalive is wire bytes, not content: it does not set `content_committed` (failover
stays possible before the first real frame), does not reset `first_event_ms` / `idle_ms`,
carries no tokens and writes no attempt row. A pre-content failure after headers went out
is an in-protocol SSE error frame on HTTP 200 (OpenAI Chat `data: {"error":{…}}\n\n`;
Responses `event: error\ndata: {"type":"error",…}\n\n`; Anthropic
`event: error\ndata: {"type":"error","error":{"type":"api_error","message":…}}\n\n`),
never followed by `[DONE]`; before headers it is HTTP 504 as before. Anthropic 504 maps
to `timeout_error`. `first_event_ms` is evaluated on content/state frames only —
upstream pings, comments and empty deltas are dropped by translation and never satisfy
or reset it.

**Per-entry `timeout_ms` (D248).** A provider descriptor may set an optional `timeout_ms:
u64` on a `model` or on an entry `manifest` (`provider-contract.md` "Versioning and
capabilities"; WIT `timeout-ms: option<u64>`). Absent → the global key of the surface
(`first_event_ms` streaming / `nonstream_ms` non-streaming for models, `tool_run_ms` for
tools, `media_ms` for media). `> 0` → that entry's attempt deadline, capped by
`total_ms` when set and by 30 days (`2_592_000_000`); `0` → no deadline for that entry.
A module cannot raise its own deadline above the config clamp. `idle_ms` stays global.
Example: a batch tool `timeout_ms = 604_800_000` (7 days), a 3D render `86_400_000`
(24 h).

**Per-request overrides (D248, D257).** Only with `[timeouts] allow_request_override =
true` (default `false`); ignored otherwise. Headers: `x-atomic-router-timeout-ms`,
`x-atomic-router-first-event-ms`, `x-atomic-router-idle-ms`,
`x-atomic-router-keepalive-ms`. A nonzero header value is clamped to its ceiling —
`x-atomic-router-timeout-ms` to `min(header, total_ms)` when `total_ms > 0` (else 30
days), `first-event`/`idle` to `min(30 days, config value when > 0)`, `keepalive` to
`min(1000..=300000, config keepalive_ms when > 0)`; `0` disables that deadline for the
request on any of the four headers; a malformed value is ignored (no error).

Queue wait counts only against `total_ms`, never against an attempt deadline; an attempt
deadline (the global `first_event_ms`/`nonstream_ms`/`tool_run_ms`/`media_ms` or the
entry's `timeout_ms`) starts when the invocation acquires an instance — except a realtime
open, whose `first_event_ms` starts at the invoke call and includes pool-queue wait
(D100). A nested
`call-plugin` invocation (depth > 0) runs under the outer invocation's pool permit and does
not acquire a second permit (D217), so a depth-2 request holds one permit and nested calls
cannot starve the pool; pool acquisition is deadline-aware (a top-level invoke waiting
for a permit stops at its outer `total_ms` deadline with `timeout`); nested invocations
still use the dependency's own surface deadline capped by the remaining outer deadline. Realtime
sessions are bounded by `realtime_max_s` / `realtime_idle_s` only (`first_event_ms` bounds
the open); `total_ms` and `idle_ms` do not apply. Pool: `max_instances` is a global cap on concurrently executing
wasm instances across all plugins; extra invocations wait in one global FIFO queue;
realtime sessions pin one instance and are capped at `max_realtime_sessions` (a 17th is 503
`overloaded` before upgrade); boot requires `max_realtime_sessions <= max_instances` (D101).
Bounded by 64 × 512 MiB of guest linear memory (= 32 GiB arithmetic; not a separate
enforced cap). Host-side limits (D223): guest `table_elements = memory_mib × 1024`
(instances 16, tables 16, memories 8, trap on grow failure); stream pipe channels hold 64
chunks with backpressure; a nested `call-plugin` stream is collected up to 64 MiB
(`provider_error {502, stream_overflow}` beyond); `http-fetch` response bodies are capped
at 64 MiB while reading; guest `log` messages are capped at 8 KiB. `cpu_budget_ms` is
cumulative per invocation (one absolute epoch count per store, not re-armed per streamed
item or realtime event; D224).

There is no `[embeddings]` section in v1 (semantic search deferred, D70).

**Paths and bootstrap order** (D82):
- `~` in any path value expands to `$HOME`. `[paths] managed_dir` must be absolute or
  `~`-rooted. `[database] path` may be absolute/`~`-rooted (possibly outside `managed_dir`);
  a relative path resolves against `managed_dir`.
- `--config <path>` pointing at an absent file is a first boot: the embedded default is
  written at that path (parent directories created); with no `--config`, at
  `~/.atomic-router/config.toml` (D105). A file that fails to parse → exit non-zero naming
  the key (D101).
- Permissions (D199): the process sets `umask(0o077)` at startup; boot tightens the
  managed tree (`0700` for `managed_dir`, `plugins/`, `models/`, `logs/`, `updates/` and
  its `previous/` and `<version>/`, every `plugins/<slug>/` and its `data/`; `0600` for
  `config.toml`, `admin.token`, `run.json`, `updates/state.json` (and the planned
  `telemetry.json`, D255), downloaded update files and `.part` files, `router.sqlite3` +
  sidecars, `module.wasm`, plugin `/data` files and log files; `0755` for the staged and
  previous update binaries);
  install paths create plugin/data dirs `0700` and `module.wasm` `0600`. Guest-created
  `/data` files are `0600` via the process umask.
- First-boot order: parse config (absent → embedded default) → create `managed_dir`,
  `plugins/`, `models/` (0700) → write the default `config.toml` at the effective config
  path if absent (0600) → tighten state permissions → open the database (create `0600`,
  WAL, migrate, tighten `-wal`/`-shm`) → load
  or create `admin.token` (32 random bytes hex, 0600; an existing token must be ≥ 32 ASCII
  graphic chars or boot fails) → bind the three listeners (`host:port`; port `0` accepted;
  when a configured address cannot be bound, e.g. the port is busy, log WARN naming the
  listener, configured address, bound address and error, and bind the same host on an
  OS-assigned port `:0`, D180) → log INFO the MCP Host allowlist and WARN for every
  non-loopback listener → install
  `[plugins] default` (dependencies resolved transitively, D148; missing assets are fetched
  in parallel, bounded to 4 concurrent fetches; D216) → boot module self-heal:
  for every active plugin whose `plugins/<slug>/module.wasm` is missing (e.g. a database
  restored without `plugins/`) re-fetch the wasm from its recorded source id
  (`plugins.source_ref`/`id`; GitHub token and `ATOMIC_ROUTER_GITHUB_BASE_URL` rules as
  install) and reinstall it keeping settings and operator prices; a failed reinstall marks
  the plugin `status = "error"` with `status_error` and logs a WARN (D199) → ensure every
  active plugin's declared dependencies are installed (missing ones resolved/installed,
  warning on failure) → describe active plugins (snapshot catalogs only, no sync; an
  undescribable plugin is `status = "error"` with `status_error`) → write
  `<managed_dir>/run.json` (0600, atomic temp+rename) with the actual bound addresses →
  log INFO `listening data=<addr> mcp=<addr> admin=<addr>` once, all boot work done (the
  readiness line, D105) → start the four background tasks: the `catalog_sync_loop` (first
  pass immediately, D147), the update loop (first check 90 s + jitter 0–90 s when
  `[update] enabled`, D247), the daily raw retention prune (D68) and the analytics rollup
  prune (boot + daily, D251); a telemetry task is planned, not in v0.5.0 (D255). The update boot guard runs before the
  database: a pending update increments `boots` and more than 2 failed boots restore the
  previous binary and exit 75 (D247). On clean shutdown (SIGINT/SIGTERM, e.g. service stop) the listeners
  stop gracefully and `run.json` is removed (D196). Logs go to **stderr** (D105). The
  readiness addresses are the actual bound ones; every self-reference uses them: the
  injected system-prompt MCP URL (unless overridden), the MCP Host allowlist, the
  non-loopback WARNs, `run.json`, `admin_connect_info` and `connect`, while the admin UI
  uses relative URLs (D180, D196).

**Managed directory layout** (`~/.atomic-router/`, directories `0700`, files `0600`, D199):

```
config.toml                       boot config, 0600 (it can hold data_tokens); tightened on every load
router.sqlite3                    SQLite database (+ -wal, -shm), mode 0600 (D135)
admin.token                       admin bearer token, 32 random bytes hex, mode 0600 (first boot; `atomic-router rotate-admin-token` rewrites it)
run.json                          runtime address file: {pid, started_at, data: "host:port", mcp, admin, version} with the ACTUAL bound addresses, 0600, written at boot after the listeners/boot work and removed on clean shutdown (D196)
updates/                          0700: state.json (0600, update state), .lock (0600), <version>/ (0700: <asset>.tar.gz, SHA256SUMS, SHA256SUMS.minisig 0600; extracted atomic-router 0755), previous/atomic-router-<old> (0755) (D247)
plugins/<slug>/module.wasm        the copied wasm component, 0600 (D199)
plugins/<slug>/data/              0700; the plugin's private data dir, the only WASI preopen (/data); holds plugin-owned files (JSON snapshots, profile/resume/application data), created 0600 by the router's umask (D199)
models/                           reserved (empty in v1)
logs/                             service logs, 0700, files 0600 (created by `service install`, D182, D199)
```

**Runtime address file and discovery (D196).** `run.json` is the source of truth for the
bound listener addresses. `atomic-router connect` reads it: when its pid is alive and the
recorded admin listener answers `/healthz` (500 ms probe) it is live and `connect` fetches
`GET /api/v1/admin/connect` from the recorded admin address (or, if that endpoint does not
answer, renders the recorded addresses without catalog counts); `--data-addr`, `--mcp-addr`
and `--admin-addr` given to `connect` are applied to the configured fallback (and tried as
admin candidates) and validated like `[listen]`. When `run.json` is absent, stale or
unreadable, `connect` tries the configured/overridden admin listener and otherwise prints
the configured (or overridden) addresses with a note naming `run.json`, the
`listening data=<addr> mcp=<addr> admin=<addr>` readiness line / service log and the admin
UI Connect page — never a false "not answering" note while the router is live.
`service status` likewise reports `running: yes` only from a live `run.json` + `/healthz`
probe (not from label presence), adds `loaded:` from the service manager, prints the live
addresses when running, and warns when the loaded launchd job's plist path is not this
install's unit; a loaded job that is not answering is reported `running: no` with a note
and the last lines of the log (`crash-looping`, D197).

**Backup and restore (D199).** The complete backup set is: `router.sqlite3` (SQLite online
`.backup` while running, or a stop-and-copy of the database), `admin.token`, `config.toml`,
and the whole `plugins/` directory (every `plugins/<slug>/module.wasm` and
`plugins/<slug>/data/`). Restore the files while the router is **stopped** (the service is
stopped via `atomic-router service stop`), then start it. A database-only restore (without
`plugins/`) still boots: boot self-heal re-fetches each active plugin's `module.wasm` from
its recorded source id and reinstalls it (network required for GitHub ids); if a fetch or
reinstall fails the plugin is marked `status = "error"` with `status_error` and reported by
both `admin_plugins_list` and `admin_plugins_get` (never `active` for an undescribable
plugin).

**Service mode (D182, D183, D197).** `atomic-router service install|uninstall|status|start|stop|restart`
manages a login service that runs `atomic-router --config <absolute config path>`; `--config`
is respected and `install` first ensures the config exists (writing the embedded default if
missing, via the bootstrap). The unit carries the install-time environment so `~` paths
resolve to the real config/data: `HOME=<install-time HOME>` and
`PATH=/usr/bin:/bin:/usr/sbin:/sbin`, `Umask 0077` (launchd `Umask` 63 / systemd
`UMask=0077`), log directory `0700`, log files `0600`. macOS: LaunchAgent
`~/Library/LaunchAgents/<label>.plist`, `<label> = com.aimlapi.atomic-router.<8 hex of
the canonical config path>` (two installs/HOMEs get distinct labels and plists and
coexist), with `ProgramArguments = [exe, --config, abs_config]`, `EnvironmentVariables`,
`Umask`, `RunAtLoad = true`, `KeepAlive = true`, `StandardOutPath`/`StandardErrorPath`
under `~/.atomic-router/logs/`. Install is idempotent and race-free: write the plist
atomically → `launchctl bootout` an existing job and poll `launchctl print` until it is
gone → `launchctl bootstrap gui/<uid> <plist>` (fallback `load -w`, one unload/retry when
the job is already loaded) → `enable gui/<uid>/<label>` → `kickstart -k` with backoff
retries (100/250/500/1000/2000 ms) and verify the job is loaded; a real failure returns
nonzero with a clear message, restores the previous plist and, when it was running,
bootstraps/kickstarts it again (a fresh failed install removes the plist); it migrates a
pre-D197 fixed-label job (`com.aimlapi.atomic-router` in this HOME: bootout, remove its
plist, restore on failure), `status` warns while a legacy job is loaded and `uninstall`
removes it. `start`/`stop`/`restart` are likewise idempotent and require the unit. Linux: systemd user unit
`~/.config/systemd/user/atomic-router.service` (`ExecStart=<exe> --config <abs_config>`,
`Environment` HOME/PATH, `UMask=0077`, `Restart=on-failure`, `WantedBy=default.target`,
output appended under `~/.atomic-router/logs/`), installed with `systemctl --user
daemon-reload` and `systemctl --user enable --now atomic-router.service` (a failure
restores the previous unit and nonzero-exits), printing the `loginctl enable-linger $USER`
hint. Other OSes return a clear error. `status` prints `installed:`, `loaded:` (service
manager: `launchctl print gui/<uid>/<label>` / `systemctl --user is-active`), `running:`
(from `run.json` + `/healthz`, D196), the live `addresses:`/`admin_ui:` when answering,
the unit path and log dir; it warns when the loaded launchd job uses another plist than
this install's unit and, when the job is loaded but not answering (crash loop), reports
`running: no` with a note and the last log lines. `uninstall` boots out / disables,
removes the unit and leaves config and data. `install.sh` runs `service install` by default
after installing the binary (`ATOMIC_ROUTER_NO_SERVICE=1` skips it), prints step lines
(Downloading/Verifying checksum/Installing/Starting service) with `curl --progress-bar` on
a terminal stderr (D183); after a successful `service install` it waits briefly
(`ATOMIC_ROUTER_START_TIMEOUT`, default 30 s) for `<managed_dir>/run.json`, prints the
ACTUAL bound URLs (warning loudly for each configured port that fell back), the admin token
path and the client-key line (`Client key: any value, e.g. atomic-router-local — see the
`atomic-router connect` command), and prints `Next steps` without the stale "Start the router"
line when the service is running; a failed `service install` or a service that never
answers exits nonzero (1) saying the router is not running, with the manual start/retry
commands and log path.

`<slug>`: `github_<org>_<repo>__<asset>` or `local_<stem>`, lowercased, chars outside
`[a-z0-9._-]` → `_` (D77).

`[oauth]` is part of `config.toml` (D271, D272), shown in §2 above.

`[oauth] redirect_uri`, when set, must be `https://` or loopback `http://`. The admin
listener also serves `GET /oauth/callback` (no bearer): 200 `text/html` success
("connected — you can close this tab"), 400 `text/html` failure, 404 `text/html` unknown
state; never token material, before the SPA fallback. `atomic-router auth <plugin>`
(`--flow`, `--no-browser`, `--complete <url>`, `--status`, `--disconnect`, `--timeout`)
drives the same admin REST ops from the CLI.

## 3. Pricing, usage and cost (D62, D85, D86)

- **Price descriptor** (stored as JSON in `models.price` / `entries.price`):
  `{"currency":"USD","rules":[{"measure":"input_tokens","rate":3.0,"per":1000000}]}`.
  Validation: USD only, `per > 0`, `rate >= 0`, ≤ 64 rules (`provider-contract.md`).
  **Unknown / unavailable price** is the valid empty rule list
  `{"currency":"USD","rules":[]}` (D147): cost 0 unless the module reports
  `measures.usd`, `sort_price` = the 1e30 sentinel (sorts last), and `/v1/models`
  `?include=pricing` reports the absent token rates as `null`. A free per-call service
  declares a zero-rate `calls` rule instead (cost 0, `sort_price` 0).
- **Authoritative `usd`** (D294): when the effective price has a `usd` rule **and** the
  usage block has a `usd` measure (even `0`), cost = Σ `usd × rate / per` over the `usd`
  rules and every non-`usd` rule is skipped; otherwise cost = Σ over all matching rules
  as below. Entries may therefore carry a listed rule (for `sort_price`/UI) plus `usd`
  without double counting.
- **Usage** (reported by the module in the normalized `usage` block): `input_tokens`,
  `output_tokens`, `cached_input_tokens`, and `measures` — named counters for
  media/tools/realtime (`seconds`, `images`, `calls`). Convention (D85): `input_tokens` is
  uncached input, `cached_input_tokens` cached input; total prompt = their sum; modules
  normalize to it. Required per surface: see `provider-contract.md`.
- **Cost** = the authoritative-`usd` rule above, else Σ `usage[measure] × rate / per` over
  the effective price rules; a measure with no rule costs 0. `telemetry` computes it; the
  module never does. Measures outside the normalized token triple (`cache_write_tokens`,
  `cache_write_1h_tokens`, `reasoning_tokens`, `audio_input_tokens`, `audio_output_tokens`,
  `cached_audio_input_tokens`, `image_tokens`, `image_output_tokens`, `web_search`,
  `requests`, `images`, `megapixels`, `seconds`, `characters`, `input_characters`,
  `tokens`, `pages`, `compute_seconds`, `steps`, `calls`, `usd`, `call_<slug(tool tag)>`)
  live in `usage.measures` (D294).
- **`sort_price` owner** (D86): the pure function `shared::price::sort_price(surface,
  &price)` computes the scalar; `catalog` calls it on every catalog write and `control`
  calls it on every operator price set/reset, writing the effective price and scalar
  together. **Canonical usage → `sort_price`**:

| surface | canonical usage |
| --- | --- |
| chat | `{input_tokens: 1000, output_tokens: 1000}` |
| embedding | `{input_tokens: 1000}` |
| decision | `{input_tokens: 1000, output_tokens: 1000, requests: 1}` (D294) |
| audio_tts, audio_stt, realtime | `{seconds: 60}` |
| tool, media entry | `{calls: 1}`, else the `usd` rule's `rate / per` when no `calls` rule exists (D294) |

  No matching rule → `sort_price` sentinel (1e30, sorts last). Ties: `plugin_id`, then
  declared name. `entries.sort_price` orders `admin_tools_list` (ascending, ties
  `mcp_name`, D105).
- **Operator edits**: `admin_models_set_price` / `admin_tools_set_price` set `price` and
  `price_source = 'operator'`; refresh overwrites only `price_source = 'plugin'` rows and
  always updates `plugin_price`; `admin_models_reset_price` / `admin_tools_reset_price`
  copy `plugin_price` back and set `price_source = 'plugin'`.

## 4. Error envelope (D67, D81)

`RouterError { kind, status, code, message, details? }`. For every router-originated error
`code = kind`; for `provider_error` `code` is the provider's `code` and `status` its
status. `details` is a field of `RouterError` only: it is serialized in the **admin REST**
envelope and the **MCP** tool-error JSON text; the data-plane envelopes (OpenAI, Anthropic,
Decisions) carry no `details` field — their clients see `code`/`type` and `message` (the
message names the deadline, setting or limit where relevant), and the request record keeps
`error_code` / `error_message` (D114). The complete closed set of kinds:

| kind | HTTP | when |
| --- | --- | --- |
| `invalid_request` | 400 | body is not JSON / no `model` / undecodable body / bad admin arguments / bad alias target / bad setting value / bad query parameter / bad install `source` (`details.field = "source"`, with `hint`/`example`/`docs`, D263–D264) |
| `payload_too_large` | 413 | body > `body_limit_bytes` |
| `unsupported_media_type` | 415 | wrong content type |
| `unauthorized` | 401 | missing/wrong admin bearer token (REST admin, D79), missing/wrong `[auth] data_tokens` token on the data plane (D136), or missing/wrong data token on `/mcp` when `[mcp] require_token = true` (D211) |
| `unknown_model` | 404 | no canonical model or alias by that name for the requested surface (after lazy refresh); the message points at `/v1/models` or `search_tool` (D200) |
| `not_found` | 404 | unknown route, record, plugin, alias, model row, tool row (admin price ops), registry (`details.resource = "registry"`), registry plugin entry or undeclared setting |
| `method_not_allowed` | 405 | wrong method on a known route |
| `configuration_error` | 400 | final failure is a missing required setting (module `provider-error` status 400, code `missing_setting`, message `<setting>`) |
| `conflict` | 409 | a registered `mcp_name` or a plugin `slug` already belongs to another plugin, two entries of one descriptor normalize to the same `mcp_name`, an `mcp_name` normalizes to a reserved router name (`search_tool`, `admin_*`) (D64, D86, D105), an admin plugin short reference is ambiguous (`details.candidates`, D203), a registry install/update fails the contract or router-version gate (`details.reason = "contract_incompatible" | "router_version_too_old"`), or a plugin-update op has nothing to do (`details.reason = "no_update" | "incompatible" | "update_in_progress" | "update_all_in_progress" | "update_disabled"`, D265, D266); alias shadowing is legal (D72) |
| `invalid_descriptor` | 400 | install/refresh descriptor validation failed (D84, D99) |
| `invalid_skill` | 400 | install/refresh skill validation failed (D84, D99) |
| `install_failed` | 502 | install-time fetch, verify (sha256/size), describe or install-hook failure (admin op only; `details.stage` ∈ `fetch | verify | describe | install | dependency | registry`); a bad local `file:/abs/path.wasm` source is 400 `invalid_request` (`details.field = "source"`), not 502 (D136, D261, D263, D266) |
| `overloaded` | 503 | `max_realtime_sessions` reached (`details.limit` = `"max_realtime_sessions"`, D105) |
| `rate_limited` | 429 | `[limits] rate_limit_rpm` exceeded on the data plane or `/mcp` (`details.limit` = `"rate_limit_rpm"`, `Retry-After` header = seconds until the next fixed window, D203, D226) |
| `budget_exceeded` | 429 | `[limits] budget_usd` spend cap reached for the current `budget_period` on a billable data-plane route (D141; the model is validated first, D203) or on a priced MCP catalog `tools/call` entry (tool error `code = budget_exceeded`, D215, D245) |
| `chain_exhausted` | 502 | every target failed before commit and the last failure was a module protocol failure (no more specific kind) |
| `timeout` | 504 | a deadline hit before commit and no provider error applies (`details.deadline`: an attempt deadline, see details, D105) |
| `wasm_trap` | 502 | module trapped, exceeded `cpu_budget_ms`, or ran out of memory |
| `provider_error` | provider status (502 when an in-band pre-commit stream `finish` error had no HTTP status, D188) | the provider's own error, message unchanged (D16); data-plane error responses carry `X-Atomic-Router-Provider: <plugin_id>` and the error carries `details.provider` (D203) |
| `internal` | 500 | router bug |
| `cancelled` | 499 | client disconnected (record only) |

**Terminal-failure rule (last-failure-wins, D81)** — the same text in architecture §11 and
the flows: chain exhausted before commit → the last attempt's failure in its own kind:
provider error (module `provider-error`, or a stream `finish` with `reason = "error"` before
any client event was written, whose attempt row has `http_status` NULL, D188) →
`provider_error`; deadline (`first_event_ms` / `nonstream_ms`, an entry `timeout_ms`, or
the surface deadline) → `timeout` 504; trap / `cpu_budget` / memory → `wasm_trap` 502;
missing setting → `configuration_error` 400; session limit → `overloaded` 503; module
protocol failure (undecodable or schema-less result envelope) → `chain_exhausted` 502;
`total_ms` expiry before commit → `timeout` 504 (`deadline: "total_ms"`). After headers
(wire commit, D248) a pre-content failure is an in-protocol SSE error frame on HTTP 200,
never followed by `[DONE]`; after content commit: in-protocol error event with code
`timeout` for `idle_ms` / `total_ms`, no failover.

**Realtime WS upgrade refusal (D123):** a pre-commit upstream WebSocket upgrade refusal is
a `provider_error` returned by the module. The host's `ws-connect` error string is
`HTTP error: <status> <reason>: <body>` (body ≤ 2048 bytes, sanitized, omitted when
empty); when that body is a JSON error envelope the module's `provider_error` keeps the
upstream status, code and message (e.g. 403 `realtime_not_eligible`), otherwise code
`upstream_error` with the status text and bounded body. The attempt row records that
status/code/message and the OpenAI Realtime server `error` event carries the code and
message.

**Actionable details (D264).** Every admin REST and MCP tool-error `details` object may
carry three guidance keys merged into it: `hint` (the one-line fix), `example` (a
corrected value or command, when one can be computed, e.g. a good install source or
alias target) and `docs` (a documentation URL, `docs/install` / `docs/usage`). They are
added by `RouterError::with_hint/with_example/with_docs`; they appear only in the admin
REST envelope and MCP tool-error text (never in data-plane envelopes — there the fix is
inline in `message`, e.g. a missing setting names the setting, an unknown model points
at `/v1/models` and `search_tool`).

**`details` shapes** (object on `RouterError`; omitted when none; emitted only in the admin
REST envelope and MCP tool-error text, D114; plus the optional `hint`/`example`/`docs`
keys above): `configuration_error {plugin_id,
setting}`; `invalid_request {field?, candidates?, example?, hint?, docs?}` (the
candidates/example on an ambiguous media model, D201; `field = "source"` on install errors,
D263); `unknown_model {model, surface?}`; `not_found
{resource, id, candidates?}` (plugin short-reference miss lists candidate short names,
D203; registry misses name `resource = "registry"`); `conflict {mcp_name?|slug?|dependents?|
candidates?|reason?}`; `provider_error {provider}` (D203); `invalid_descriptor` /
`invalid_skill {errors: [string]}`; `install_failed {stage: "fetch"|"verify"|"describe"|"install"|"dependency"|"registry", dependency?}`
(D148, D261, D263);
`overloaded {limit: "max_realtime_sessions"}`; `rate_limited {limit: "rate_limit_rpm"}` (D203); `budget_exceeded {limit: "budget_usd", budget_usd, spent_usd, remaining_usd, period}` (D141); `timeout {deadline}` (the closed vocabulary: `first_event_ms`, `nonstream_ms`, `idle_ms`, `total_ms`, `tool_run_ms`, `media_ms`, `decision_ms`, `audio_ms`, `embedding_ms`, `realtime_idle_s`, `realtime_max_s`, `analytics_query_ms` (the 3 s reader deadline of `admin_analytics_query`, D251); an entry `timeout_ms` or per-request header override is reported under its config key, D248; `describe_ms` and `install_ms` are not `timeout` deadlines, D105, D109).

Per-listener envelopes:

- **OpenAI** (Chat, Responses, Embeddings, Audio, Images, Realtime pre-upgrade rejects, `/v1/models`): `{"error":{"message":"…","type":"<code>","param":null,"code":"<code>"}}` (no `details` field, D114)
- **Anthropic Messages**: `{"type":"error","error":{"type":"<mapped>","message":"…"}}` —
  `400→invalid_request_error`, `401→authentication_error`, `403→permission_error`,
  `404→not_found_error`, `429→rate_limit_error`, everything else `api_error` (no `details` field, D114).
- **Decisions**: `{"error":{"code":"…","message":"…"}}` (no `details` field, D114)
- **Admin REST** (and admin operations' MCP representation): `{"error":{"code":"…","message":"…","details":…?}}`
- **MCP**: JSON-RPC errors for protocol failures (`-32602` unknown tool / invalid params,
  `-32603` internal); a tool execution failure (including an admin tool's `RouterError`) is
  `CallToolResult { isError: true, content: [{type:"text", text:"{\"error\":{\"code\":\"…\",\"message\":\"…\",\"details\":…?}}"}] }`.
- **Mid-stream after commit** (and after headers, before content commit, once a keepalive went out, D248): OpenAI Chat SSE `data: {"error":{…}}\n\n` then close (no `[DONE]`);
  OpenAI Responses `event: error\ndata: {"type":"error","code":"…","message":"…","param":null}\n\n`;
  Anthropic `event: error\ndata: {"type":"error","error":{"type":"api_error","message":"…"}}\n\n`;
  Realtime server event `{"type":"error","error":{"type":"server_error","code":"…","message":"…"}}`
  then WebSocket close 1011.
- **P0 stubs** (`ingress`, `mcp`, `control` until their phases; D107): unknown path → 404,
  wrong method on a known path → 405, body in the listener's envelope — OpenAI (`ingress`),
  admin `{"error":{"code":"…","message":"…"}}` (`control`), and JSON-RPC
  `{"jsonrpc":"2.0","id":null,"error":{"code":-32601,"message":"…"}}` (`mcp`).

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
| POST | `/v1/images/generations` | media | OpenAI Images (record kind `image`, below) |
| GET | `/v1/models` | listing | OpenAI shape; Anthropic shape iff the request carries the `anthropic-version` or `x-api-key` header (presence, any value; header names case-insensitive); opt-in `?include=pricing,aliases` (D141) and `?surface=chat\|realtime\|decision\|audio_tts\|audio_stt\|embedding` (repeatable or comma-separated, D202) |
| GET | `/v1/realtime?model=<name>` | realtime | OpenAI Realtime (WebSocket upgrade; 101 then JSON events) |
| GET | `/healthz` | ops | `200 {"status":"ok"}`, no auth (D136) |
| GET | `/readyz` | ops | `200 {"status":"ready"}` / `503 {"status":"not_ready"}` (database check), no auth (D136) |

Detection is path-first. Anything else → 404 `not_found` in the OpenAI envelope; wrong
method → 405. `/healthz` and `/readyz` bypass `[auth] data_tokens`, the rate limit and
CORS; every other route passes the opt-in auth (401 `unauthorized`), per-token fixed-window
rate limit (429 `rate_limited` + `Retry-After`), spend budget (429 `budget_exceeded` on billable routes
when `[limits] budget_usd` is reached, D141; `/v1/models` and ops routes are never blocked)
and CORS handling described in §2 (D136), then the route table. Chat bodies are
`application/json` only. The `/v1/models` shape trigger is
header presence only — either `anthropic-version` or `x-api-key` is on the request (any
value, empty included; header names case-insensitive; neither is validated or treated as a
key), otherwise the OpenAI shape (D120). `/v1/models` lists canonical names of
all standardized-surface models (chat, realtime, decision, audio, embedding) — never opaque
entries — deduplicated, sorted by `id` ascending. Shapes: OpenAI
`{"object":"list","data":[{"id","object":"model","created":0,"owned_by":"atomic-router"}]}`;
Anthropic `{"data":[{"id","display_name":"<id>","created_at":"1970-01-01T00:00:00Z","type":"model"}],"has_more":false,"first_id":<id|null>,"last_id":<id|null>}`
(`created_at` RFC 3339 string; empty list → `first_id`/`last_id` null).
With `?include=pricing`, each entry also carries
`pricing: {currency, input_per_million, output_per_million, cached_input_per_million, rules, source, surface}`
from the effective price of the cheapest standardized-surface target for that canonical
name (ordered `sort_price`, `plugin_id`, `declared_name`; a token measure with no rule is
`null`); with `?include=aliases`, each entry also carries `aliases: [alias, …]` sorted
(`[]` when none). Both fields appear in both shapes when requested; the default response
omits them (D141, D142). `?surface=` filters the listed canonical names to models that
have a row on one of the requested surfaces (a name with rows on several surfaces appears
once); it combines with `include`, an unknown surface value is 400 `invalid_request`
(`details.field = "surface"`), and an empty value is ignored (D202).

**`POST /v1/decisions` wire (D92, D150)** — request
`{"model":"<canonical name>","state":<any JSON>,"questions":[…],"assets"?:{"<placeholder>":{"mime","data_base64"}}}`;
a question is `{"id","prompt","options":[{"value","description"?}]}` (choice, `type`
omitted or `"choice"`) or carries `"type": "noul"` with optional `criteria {true?,
false?}`, `"type": "score"` with ordered `criteria` (1–10), or `"type": "box"`; `prompt`
is the instructions. `model`, `state`, `questions`, `assets` are the top-level fields;
missing/empty `model` → 400 `invalid_request`; unknown model for surface `decision` → 404
`unknown_model`. The module payload is `atomic-router.decision.request/v1` without `model`
(`provider-contract.md`). Response
`{"answers":[{"question_id","type","…type fields"}],"usage":{"input_tokens","output_tokens","cached_input_tokens","measures":{"requests":1}}}`
— the normalized response with `schema` stripped: choice answers carry `choice`,
`confidence`, `probabilities`; noul `noul`; score `score`, `confidence`, `legend`,
`probabilities`; box `box`, `confidence`. Unknown top-level request fields go to
`extensions` (D88).

**Local request validation (D143, D114).** Chat bodies keep the transparent-pipe rule
(unknown top-level fields survive in `extensions`), but each wire format's obvious required
fields are checked locally in `decode_chat_request` before decoding: `/v1/chat/completions`
requires a non-empty `messages` array; `/v1/responses` requires `input` (a non-empty string
or non-empty array) — a chat-shaped body (`messages`, no `input`) → 400 `invalid_request`
"`input` is required for /v1/responses (did you mean /v1/chat/completions?)"; `/v1/messages`
requires a non-empty `messages` array and `max_tokens`. Missing, empty or wrong-type
required fields → 400 `invalid_request` with the message naming the field (the `RouterError`
sets `details.field`, but no data-plane envelope carries `details` — OpenAI and Anthropic
clients see their own error fields and the message, Decisions `code` and `message`, D114).
Valid bodies decode as before.

**`POST /v1/images/generations` wire (D143)** — OpenAI Images request
`{"model","prompt","n"?,"size"?,"response_format"?}`. `model` resolves like `tools/call`
(D137, D201: exact registered `mcp_name`, then the provider-qualified `<short>:<local_name>`
form such as `fal:fal_fal-ai_flux_schnell`, else a unique declared entry name; one lazy refresh on a
miss) and must be a catalog `media` entry; tool entries, missing `model`/`prompt` and bad
fields → 400 `invalid_request` (message naming the field; `RouterError.details.field` is
set but no data-plane envelope carries `details`, D114), unknown name → 404
`unknown_model`, ambiguous name → 400 `invalid_request` listing the candidates
(priced/curated first) and a resolvable example. The missing/unknown/not-media messages
show a resolvable example from the installed media entries (provider-qualified when
unambiguous, cheapest priced first) instead of an ambiguous bare name (D201). Mapping
onto the entry's opaque arguments (the entry's input schema decides the names): `prompt` →
`prompt`; `n` → `n` when the schema declares `n`, else `num_images` when it declares
`num_images`, else `n` — bounded by the property's schema `maximum` when declared,
otherwise 10 for `n` and 4 for `num_images`; `size` (`<width>x<height>`, 1..14142 each) →
`image_size: {width, height}`; `response_format` only `"url"`. The entry runs on the media invoke path
(`surface = media`, `entry = manifest.name`, `media_ms` deadline, opaque envelope, one
attempt row kind `media`, cost from the entry's effective price) and returns
`{"created": <unix seconds>, "data": [{"url": ...}]}`. An opaque `is_error` result → 502
`provider_error` with the entry's code/message; a media result with no image URL → 502
`chain_exhausted`; host failures map as on the other surfaces (last failure in the OpenAI
envelope). The record has kind `image`, wire format `openai_images`, model = the requested
`model`, `http_status` 200/error, and `media_output`.

**`GET /v1/realtime` rejects before upgrade (D83)**, in the OpenAI envelope: missing/empty
`model` → 400 `invalid_request`; unknown model → 404 `unknown_model`;
`max_realtime_sessions` reached → 503 `overloaded`. After 101, a pre-commit failure is the
Realtime server `error` event + close 1011; the commit point is the first server event.

## 6. Admin operations (D63, D79, D93)

Listener `[listen] admin`, default `127.0.0.1:8789`, prefix `/api/v1/admin`; every REST
request carries `Authorization: Bearer <token>` from `<managed_dir>/admin.token` (D69,
D79) — compared in constant time against the file re-read on each request, so
`atomic-router rotate-admin-token` invalidates the old token immediately (D136). The 40
`admin_*` MCP tools ride the MCP plane (D79): anything reaching `/mcp` can call all of
them — any-key by default, or gated by `[mcp] require_token = true` + a configured
`[auth] data_tokens` token (D211). Over MCP, `admin_settings_list {"reveal": true}` returns plaintext secrets
only when the MCP request carries `Authorization: Bearer <admin token>` or `[mcp]
reveal_secrets = true`; otherwise reveal is masked exactly like `reveal=false` (D135).
The admin listener also serves unauthenticated `GET /healthz`, `GET /readyz` and
`GET /metrics` (Prometheus text: uptime, request counts by kind, errors, total cost,
plugins, entries — aggregate counters, no secrets), as explicit routes before the SPA
fallback (D136). Every admin op (REST and MCP) logs one INFO `admin op` line (`op`,
`surface`, `ok`, `error_code` on failure); admin arguments are not logged (D136). Path parameters are
percent-encoded; every `{plugin_id}` path parameter — and the `plugin_id?` query filter of
`admin_settings_list` — accepts `plugins.id` or `plugins.plugin_key` (resolved by id then key), plus a unique plugin short reference (slug, short provider name or asset stem; D203)
(D105). Request and response bodies are JSON, snake_case; admin REST POST/PUT require
`Content-Type: application/json` when a body is present (wrong or missing with a body →
415 `unsupported_media_type`; an empty POST/PUT/DELETE body needs no Content-Type, D203) and a body
larger than `body_limit_bytes` → 413 `payload_too_large` (D115); every list is
`{"items":[...]}` except `admin_records_list`, which returns `{"items":[...],"counts":…,
"budget":…}` (D141); `limit?` values outside their range are clamped to the bounds, a
non-integer is 400 `invalid_request` (D105). **MCP admin tool mapping** (D93): each MCP tool takes one flat JSON
argument object whose properties are the union of the operation's path, query and body
fields under the same names; it returns the REST response JSON as MCP text content, and a
`RouterError` as `CallToolResult{isError:true}` with the error JSON text (D67/D81). The MCP
tool names are the **second** column of the table.

**Response shapes** (fields without `?` are always present; `| null` = nullable):

```
Plugin      { id, plugin_key, slug, source: "github"|"local", source_ref, version: string|null,
              sha256, status: "active"|"error"|"incompatible", status_error: string|null,
              contract, hosts: [string], installed_at, updated_at, described_at,
              dependencies: [string], missing_dependencies: [string],  // D148
              catalog_ttl_s: number, synced_at: number, sync_error: string|null,  // D147
              missing_settings: [string], models_count: number, entries_count: number }  // D184, D186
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
SearchItem  { name, description, plugin_id, score, price: Price, sort_price: number } // name = registered mcp_name; effective price (D143)
Record      { id, started_at, finished_at, kind, wire_format, model: string|null,
              entry: string|null, // first attempt entry (local tool name) for mcp_tool rows, else null (D208)
              status: "ok"|"error"|"cancelled", http_status: number|null, latency_ms,
              tokens_in, tokens_out, cached_tokens_in, cost_usd, error_code: string|null,
              error_message: string|null, attempts, tool_rounds,
              prompt_breakdown: {router_prompt, merged_tools, client}|null,  // D140
              media_output: [MediaOutput]|null }                              // D143
MediaOutput { url, kind: "image"|"video"|"audio"|"file", content_type?: string,
              width?: number, height?: number }   // D143: up to 8 items, url <= 2048 chars
Attempt     { id, request_id, attempt_index, kind: "model"|"tool"|"media", plugin_id: string|null,
              provider_model: string|null, entry: string|null, status, http_status: number|null,
              latency_ms, tokens_in, tokens_out, cached_tokens_in, cost_usd,
              usage: object|null, error_code: string|null, error_message: string|null, started_at }
Price       { currency: "USD", rules: [{ measure, rate, per }] }
ConnectInfo { version, data_url, mcp_url, admin_url, ui_url, admin_token_path,
              client_key: { mode: "any"|"required",
                            sample: "atomic-router-local" | "<your data_token>",
                            note, required_keys_count },
              mcp_requires_token: bool,   // [mcp] require_token (D211)
              models: { chat, realtime, decision, audio_tts, audio_stt, embedding }, // counts, 0 when none
              counts: { plugins, tools },   // installed plugin rows; catalog tool+media entries
              skills_uri: "skill://router/atomic-router/SKILL.md",
              snippets: { freehand, claude_code, cursor, openai_sdk, mcp } }   // D190
ConnectFreehand  { title, description, api_base, api_key, mcp_url }
ConnectClaudeCode { title, description, env: { ANTHROPIC_BASE_URL, ANTHROPIC_AUTH_TOKEN }, shell }
ConnectCursor    { title, description, base_url, api_key, mcp: { url, headers: { Authorization } } }
ConnectOpenAiSdk { title, description, base_url, api_key, python, node }
ConnectMcp       { title, description, config: { mcpServers: { "atomic-router": { url, headers: { Authorization } } } }, json }
UpdateLatest { version, tag, release_url, asset, size, sha256, signature_verified: bool }     // D247
UpdateDownload { bytes, total: number|null, started_at: ISO-8601 }                           // D247
UpdateError  { at: ISO-8601, kind: "network"|"rate_limited"|"not_found_or_private"|"unsupported_platform"|"checksum"|"signature"|"version_mismatch"|"disk_full"|"permission"|"managed_externally"|"other",
               message, retry_at: ISO-8601|null }
UpdateInfo   { current_version: string, enabled: bool, channel: "stable"|"prerelease",
               status: "idle"|"checking"|"available"|"downloading"|"staged"|"applying"|"error",
               checked_at: ISO-8601|null, last_success_at: ISO-8601|null,
               latest: UpdateLatest|null, staged: bool, download: UpdateDownload|null,
               ignored_version: string|null, applying: bool, rolled_back: bool,
               restart_required: bool, last_error: UpdateError|null,
               plugin_error: { at: ISO-8601, message }|null }                               // D247
AnalyticsResponse { source: "requests"|"attempts", from: ISO-8601, to: ISO-8601,
                    from_ms: number, to_ms: number, bucket: "none"|"hour"|"day"|"week"|"month",
                    group_by: [string], currency: "USD", totals: AnalyticsMetrics,
                    rows: [AnalyticsRow], row_count: number, truncated: bool,
                    generated_at: ISO-8601 }                                                    // D251
AnalyticsMetrics { requests, errors, error_rate: number, tokens_in, tokens_out,
                   cached_tokens_in, cost_usd: number, latency_ms_avg: number|null,
                   latency_ms_max: number|null,                       // + attempts on source=attempts
                   latency_ms_p50? / latency_ms_p95? / latency_ms_p99?: number }  // only when requested
AnalyticsRow = AnalyticsMetrics + { bucket_start?: ISO-8601, <group_by dims as keys> }  // '' dims → null
```

**`admin_connect_info` (`GET /api/v1/admin/connect`, D190).** Client connection UX: the URLs are
derived from the listener addresses actually bound at boot (port 0 resolved, wildcard
hosts mapped to loopback `127.0.0.1` / `[::1]`): `data_url = http://<data addr>` (no
`/v1`), `mcp_url = http://<mcp addr>/mcp`, `admin_url = http://<admin addr>/api/v1/admin`,
`ui_url = http://<admin addr>/`. `client_key.mode` is `"any"` when `[auth] data_tokens` is
empty (D15) and `"required"` when non-empty (D136); `required_keys_count` is the number of
configured tokens; `sample` is the non-secret `atomic-router-local` in any-key mode and the
placeholder `<your data_token>` in required mode (D203); `note` states the data-plane and
MCP rules separately and, in required mode, the configured token count (D231);
`mcp_requires_token` is `[mcp] require_token` (D211). Data-plane snippet fields use
`sample` (the placeholder in required mode); MCP `Authorization` headers use `sample` only
when `mcp_requires_token` is true, otherwise the any-key `atomic-router-local` even when
the data plane requires a token (D231). Snippets contain the bound URLs:
Freehand (`api_base: <data_url>/v1`, `api_key`, `mcp_url`), Claude Code
(`ANTHROPIC_BASE_URL=<data_url>`, `ANTHROPIC_AUTH_TOKEN=<sample>`), Cursor (`base_url:
<data_url>/v1`, `api_key`, MCP url + `Authorization: Bearer <mcp sample>`), OpenAI SDK
(`base_url`, `api_key`, Python + Node snippets), generic MCP (`mcpServers` config with
the MCP URL and `Authorization: Bearer <mcp sample>` header + pretty JSON). The UI builds
Freehand's copy-paste `freehand --provider openai-chat …` / `freehand mcp add atomic-router
…` commands and `~/.freehand/config.json` snippet from the Freehand fields and renders
`<your data_token>` in `required` mode (D209). No secret values
appear in the response over REST or MCP: the admin token is returned only as
`admin_token_path` (the local UI shows the path and a `cat <path>` copy command; the
value never leaves the file), and `[auth] data_tokens` entries appear only as
`required_keys_count`.

**Update ops (D247).** `UpdateInfo` is read from `<managed_dir>/updates/state.json` plus
the in-memory job: `current_version` is the running binary's version; `enabled` and
`channel` echo `[update]`; `status` is the state machine (`idle | checking | available |
downloading | staged | applying | error`); `checked_at` is the last check attempt and
`last_success_at` the last successful one (RFC 3339 UTC, or `null`); `latest` is `null`
unless a newer release is known and not ignored, and carries the release `tag`,
`release_url` (the changelog link, always `https://`), matched `asset`, `size`, `sha256`
and whether the signature already verified; `staged` is `true` when a verified staged binary exists for
`latest.version`; `download` is non-null while a download runs (`bytes`, `total` when the
server sent `Content-Length`, `started_at`); `ignored_version` is the one skipped version
(or `null`); `applying` is `true` from an accepted apply until the restart; `rolled_back`
is sticky after the boot guard restored the previous binary; `restart_required` =
`staged && !applying`; `last_error` is the last check/download/apply failure; `plugin_error`
is the last post-update plugin refresh warning and never changes the binary status. The
`update` object added to other JSON (see §7) is
`{"available": true, "current_version", "version", "staged", "release_url", "admin_url"}`,
present only when `latest` is non-null. `POST /update/check` is single-flight: if a check
or download is already running it returns the current `UpdateInfo` without starting a
second one; with `[update] enabled = false` it returns `enabled: false` and `status:
"idle"`. `POST /update/apply` requires a staged update: it validates the install path
(writable, not package-manager-owned), writes `pending` and answers **202** `{status:
"applying", from_version, to_version, restart, restart_in_ms: 300}`, then drains up to
`drain_timeout_s` and restarts — exit code 75 under a service supervisor (`XPC_SERVICE_NAME`,
`INVOCATION_ID`, `JOURNAL_STREAM`) or `execv` of the new binary with the original argv in
the foreground (`restart` = `"service"` or `"foreground"`); a second apply while
`applying` returns the same 202 body; no staged update → 409 `conflict` with
`details.reason = "update_not_staged"`; unwritable/foreign install dir → 409 `conflict`
with `details.reason = "install_dir_not_writable"` / `"managed_externally"` and
`details.path`; a staged binary that fails re-verification (hash, `--version` or signature)
is 409 `conflict` with `details.reason = "staged_verification_failed"`; with
`[update] enabled = false` apply is 409 `conflict` with
`details.reason = "update_disabled"`; `details.reason` is also `details.field`-free (the
reason lives in `details.reason`, the path in `details.path`). `latest.sha256` is the
release asset archive's SHA-256; the staged binary's `sha256` in `state.json`
(`StagedBinary.sha256`) is the extracted `atomic-router` executable's SHA-256, which apply
re-verifies against the staged file before replacing the installed binary. `POST /update/ignore
{version}` sets `ignored_version`, clears `latest`/stage when they are that version and
answers the resulting `UpdateInfo` (`status: "idle"`); `{"version": null}` clears
`ignored_version`; a newer version is offered again; a missing or malformed `version` is
400 `invalid_request` (`details.field = "version"`). Update
responses never contain a token or secret.

**Planned telemetry ops (not implemented in v0.5.0, D255; not among the 40 ops).**
`admin_telemetry_info` (`GET /telemetry` → `TelemetryInfo`), `admin_telemetry_send`
(`POST /telemetry/send`, body `{dry_run?: bool}` → `TelemetrySendResult`) and
`admin_telemetry_rotate_id` (`POST /telemetry/rotate_id` → `TelemetryInfo`); shapes
`TelemetryInfo { enabled, configured, disabled_by_env, install_id, endpoint, format:
"json"|"otlp-json"|"posthog-v1"|"posthog-legacy", interval_s, last_attempt_at,
last_ok_at, last_status, pending, next_due_at, schema: "atomic_router.usage/1" }`,
`TelemetrySendResult { sent, status: "sent"|"dry_run"|"disabled"|"unconfigured"|"failed",
error?, preview?: { method, url, headers, body } }`. `dry_run` builds the payload and the
exact wire request without sending; a disabled or unconfigured pipeline returns
`sent: false` with `status: "disabled"` or `"unconfigured"`; `rotate_id` writes a fresh
UUIDv4 install id and drops a pending snapshot. Full semantics are in D250; the endpoint,
token model and `json` default are in D255.

**Analytics op (D251).** `AnalyticsArgs` (REST query params = MCP tool arguments):
`source` = `requests` (default) | `attempts`; `range` = `24h` | `7d` | `30d` (default) |
`90d` | `all` (shorthand for `from` when `from` is absent: `from = to - range`); `from`
(inclusive) and `to` (exclusive) accept RFC 3339 UTC or unix milliseconds, `to` defaults
to now, the range is half-open and UTC; `bucket` = `none` (default) | `hour` | `day` |
`week` (ISO Monday start) | `month`; `group_by` = comma-separated dimensions, 0–2:
`requests` → `model, kind, status, wire_format, error_code`; `attempts` →
`plugin_id, provider_model, entry, kind, status, error_code, request_kind`; `order_by` =
`bucket_start | requests | errors | error_rate | tokens_in | tokens_out |
cached_tokens_in | cost_usd | latency_ms_avg | latency_ms_max` (default `bucket_start
asc` with a bucket, else `cost_usd desc`), `order` = `asc` | `desc`; `limit` 1..=500
(default 100); `percentiles` = comma list from `p50, p95, p99` (opt-in); filters
(equality, comma list = OR within a field, AND across fields): `model`, `kind`,
`request_kind`, `status`, `wire_format`, `error_code`, `plugin_id`, `provider_model`,
`entry` — a filter that does not exist for the chosen `source` is 400 `invalid_request`
(`details.field`). The response is flat rows plus `totals` over the **whole filtered
range independent of `limit`/`order`**: `requests`, `errors` (status != ok), `error_rate`
= errors/requests (6 dp), `tokens_in`, `tokens_out`, `cached_tokens_in`, `cost_usd`
(sum of integer `cost_nanos` / 1e9, 9 dp), `latency_ms_avg` (1 dp, `null` when no
timed rows), `latency_ms_max`; `source = attempts` adds `attempts` and counts `requests`
as a per-group `COUNT(DISTINCT request_id)` (a request whose attempts fall in different
groups is counted once in each, so rows and totals can over-count across groups). Each
row carries `bucket_start` (ISO-8601 UTC `YYYY-MM-DDHH:00:00.000Z` for hour,
`YYYY-MM-DDT00:00:00.000Z` otherwise) when bucketed and one key per `group_by` dimension
(an empty `model` is `null`); `row_count` = `rows.len()`; `truncated` is true when more
rows exist than `limit`; an empty bucketless, ungrouped query returns `rows: []` (with
zeroed `totals`). `percentiles`
adds `latency_ms_p50` / `latency_ms_p95` / `latency_ms_p99` to `totals` and every row,
computed on the raw `requests` table (`status = 'ok'` rows) with the Rust aggregate
`r_percentile(value, P)` (nearest-rank, registered on the read-only reader connection,
no SQLite compile flag, D256) and limited to the last 30 days of the requested range and
at most 1,000,000 `ok` request values per aggregate (more → `null`); with
`source = attempts` it is 400 `invalid_request` (`details.field = "percentiles"`). Attribution: `source = requests`
reads the request-level rows (one per client operation: `cost_usd` is the sum of its
attempts; `model` is the requested name, aliases stay as sent), `source = attempts`
reads `request_attempts` (`plugin_id` = provider, `provider_model` = resolved model,
`entry` = tool/media entry name); the two sources are never summed together
(`Σ requests.cost_usd == Σ attempts.cost_usd`). The rollup path answers every query
without `percentiles`; requests older than the raw retention live only in the hourly
rollups. CSV (`format=csv` or `Accept: text/csv`; `format=json` overrides `Accept`) is
REST-only, RFC 4180 with CRLF, formula-safe fields, header
`bucket_start,<group_by dimensions in order>,requests,errors,error_rate[,attempts],tokens_in,tokens_out,cached_tokens_in,cost_usd,latency_ms_avg,latency_ms_max`,
at most 50,000 rows (`Content-Type: text/csv; charset=utf-8`, `Content-Disposition:
attachment; filename="analytics.csv"`). Errors: unknown dimension/filter, bad timestamp,
bad `range`/`bucket`/`order_by`/`order`, `limit` out of range or non-integer, more than
two dims, bad `percentiles`, bad `format`, `percentiles` with `attempts` → 400
`invalid_request` with `details.field`; a query exceeding the 3 s reader deadline →
`timeout` (504, message `analytics query exceeded the 3000 ms deadline`,
`details.deadline = "analytics_query_ms"`); `internal` for a SQLite
failure; 401 without the admin bearer (REST).

**Admin UI serving (D131, D132).** The same listener serves the embedded SolidJS SPA
(`ui/dist`, crate `atomic-router-admin-ui`) on every non-API `GET`/`HEAD` path: `GET /`
and client routes → `index.html` (`Cache-Control: no-cache`); `GET /assets/*` → hashed
assets (`public, max-age=31536000, immutable`); `GET /favicon.svg` → root file; any other
committed `ui/dist` file (e.g. `/fonts/*`, the Inter OFL notice) → that embedded file
before the `index.html` fallback (D256). Static
files need no bearer token; the SPA authenticates to `/api/v1/admin/*` with the same
`Authorization: Bearer <token>` (stored in `localStorage`, any 401 returns to login).
Unknown `/api/...` paths stay JSON 404 `not_found` (JSON 405 for a wrong method) and are
never swallowed by the SPA fallback; `/api/v1/admin/*` behavior is otherwise unchanged.

`Setting.value` is the operator value; for `kind = secret` it is `"••••"` when set and
masked, `null` when unset; `reveal=true` returns the plaintext over REST (bearer) and over
MCP only with the admin bearer or `[mcp] reveal_secrets = true` (D135). Alias names are
`[A-Za-z0-9._:/-]{1,100}` (no whitespace; `/` allows shadowing canonical names such as
`openai/gpt-4o-mini`, sent percent-encoded as `%2F` in `/aliases/{alias}`; bad alias → 400
`invalid_request`, `details.field = "alias"`, D136, D200). A target that is itself an alias
key is rejected with `details.field = "target"` and the message `target "…" is itself an
alias key` (D200). `admin_plugins_get`, `admin_settings_list?plugin_id=` and
`admin_settings_set` accept a plugin short reference — `plugins.id`, `plugins.plugin_key`,
the unique `slug`, or the unique short provider name / asset stem (`fal`,
`atomic_router_provider_fal`) — in place of the id; an ambiguous short reference is 409
`conflict` with `details.candidates`, an unknown one 404 `not_found` with
`details.candidates` (D203). A local `file:/abs/path.wasm` install source that cannot be
read, exceeds `max_plugin_bytes` or fails describe is 400 `invalid_request` (`details.field
= "source"`, with `hint`/`example`/`docs`, D264); a failed fresh install removes
`plugins/<slug>/` and its rows (D136). `admin_settings_set` with `{"value": null}` clears the operator
value back to unset (kind validation skipped, D102); on a plugin with `catalog_ttl_s > 0`
it sets `synced_at = 0` and wakes the background `catalog_sync_loop` immediately so the
plugin re-syncs in the background without waiting for the tick (D155, D185); the response
is the updated `Setting` and returns before the sync finishes. `Plugin.missing_settings` is
the sorted list of required settings with no operator value and no default
(`sync_error` is null and a dynamic plugin with any entry is shown as needing its key);
`models_count` / `entries_count` are the catalog rows currently stored for the plugin
(D184, D186). `admin_records_list` order is
`started_at DESC, id DESC`; `before` is the cursor `"<started_at>:<id>"` (the last item of
the previous page), exclusive under that order (D105).

| # | MCP admin tool | REST | request → response |
| --- | --- | --- | --- |
| 1 | `admin_plugins_list` | GET `/plugins` | — → `{"items":[Plugin]}`; each `Plugin.status`/`status_error` is the effective state (an active plugin whose `plugins/<slug>/module.wasm` is missing is `error` with the read error, same as `admin_plugins_get`, D199) |
| 2 | `admin_plugins_get` | GET `/plugins/{plugin_id}` | query `descriptor?` = `full` (default) \| `summary` (no entry `input_schema`/`output_schema`, no skill file content) \| `none` (`descriptor: null`) (D299) → `{"plugin":Plugin,"descriptor":Descriptor\|null,"settings":[SettingDesc]}` (descriptor null for `incompatible`; same effective `status`/`status_error` as the list, D199) |
| 3 | `admin_plugins_install` | POST `/plugins` | body `{"source": <source>, "settings"?: {<name>: <string>}, "replace"?: "<installed plugin id or ref>"}` → `Plugin` (status may be `incompatible`; `settings` written pre-hook, D107; missing dependencies install first, D148; `source` grammar in "Install source grammar" below, D263; `replace` migrates the named installed plugin's setting values, operator prices and `/data` after success, D261) |
| 4 | `admin_plugins_remove` | DELETE `/plugins/{plugin_id}?force=true?` | → `{"removed":true}` (data dir removed too); 409 `conflict` `details.dependents` when installed dependents exist and `force` is not true (D148) |
| 5 | `admin_plugins_refresh` | POST `/plugins/{plugin_id}/refresh` | — → `Plugin` (200; describe trap/timeout or a missing/unreadable `module.wasm` → `status = error` + `status_error`; for `catalog_ttl_s > 0`: describe → `sync()` → describe, sync failure keeps the catalog, sets `sync_error`, returns `status = active`; missing required setting is a 200 no-op with `synced_at` unchanged, D147, D184, D199) |
| 6 | `admin_settings_list` | GET `/settings` | query `plugin_id?`, `reveal?` (bool, default false) → `{"items":[Setting]}` |
| 7 | `admin_settings_set` | PUT `/settings/{plugin_id}/{name}` | body `{"value":"…" \| null}` → `Setting` (null clears; else validates kind, D73, D102; dynamic plugin: `synced_at = 0` + wake the sync loop, D185) |
| 8 | `admin_aliases_list` | GET `/aliases` | — → `{"items":[Alias]}` |
| 9 | `admin_aliases_set` | PUT `/aliases/{alias}` | body `{"target":"…"}` → `Alias` (validates target, D72) |
| 10 | `admin_aliases_remove` | DELETE `/aliases/{alias}` | — → `{"removed":true}` |
| 11 | `admin_models_list` | GET `/models` | — → `{"items":[Model]}` (includes `capabilities`, D86) |
| 12 | `admin_models_set_price` | PUT `/models/{plugin_id}/{surface}/{declared_name}/price` | body `{"price":Price}` → `Model` |
| 13 | `admin_models_reset_price` | DELETE `/models/{plugin_id}/{surface}/{declared_name}/price` | — → `Model` |
| 14 | `admin_tools_list` | GET `/tools` | query `limit?` (1..500, default 100), `cursor?` (last `mcp_name` of the previous page; numeric offset when `q` is set), `fields?` (`summary` default omits `input_schema`/`output_schema` \| `full`), `q?` (FTS search, paged, real match count), `kind?` (`tool`\|`media`), `plugin?` (plugin id/key/slug/short ref), `name?` (exact `mcp_name` lookup), `price_source?` (`plugin`\|`operator`) (D299, D336) → `{"items":[ToolEntry],"next_cursor":string\|null,"total":number}` ordered by `sort_price` ascending, ties `mcp_name` ascending (D105), or by `search_tool` rank when `q` is set; `total` is the filtered match count in every mode |
| 15 | `admin_tools_search` | GET `/tools/search` | query `q`, `limit?` (1..50, default 10) → `{"items":[SearchItem]}` ranked as `search_tool` |
| 16 | `admin_tools_set_price` | PUT `/tools/{plugin_id}/{kind}/{local_name}/price` | body `{"price":Price}` → `ToolEntry` |
| 17 | `admin_tools_reset_price` | DELETE `/tools/{plugin_id}/{kind}/{local_name}/price` | — → `ToolEntry` |
| 18 | `admin_records_list` | GET `/records` | query `limit?` (1..500, default 50), `before?` (cursor `"<started_at>:<id>"`, exclusive), `model?`, `alias?` (requested model equals alias), `plugin?` (an attempt has this `plugin_id`), `kind?`, `status?` → `{"items":[Record],"counts":Counts,"budget":Budget}` (ordered `started_at DESC, id DESC`); REST also `format?=json|csv` or `Accept: text/csv` → CSV (D141) |
| 19 | `admin_records_get` | GET `/records/{id}` | — → `{"request":Record,"attempts":[Attempt]}` |
| 20 | `admin_connect_info` | GET `/connect` | — → `ConnectInfo` (bound listener URLs, client key mode/sample/count, per-surface model counts, plugin/tool counts, skill URI and client snippets; never secret values, D190) |
| 21 | `admin_update_info` | GET `/update` | — → `UpdateInfo` (reads state + in-memory job only, no network, D247) |
| 22 | `admin_update_check` | POST `/update/check` | empty body → `UpdateInfo` (immediate single-flight check; a running check returns the current state; `enabled = false` returns `enabled: false`, `status: "idle"`, D247) |
| 23 | `admin_update_apply` | POST `/update/apply` | empty body → 202 `{status: "applying", from_version, to_version, restart: "service"|"foreground", restart_in_ms: 300}`; idempotent while applying; 409 `conflict` (`details.reason = "update_disabled" | "update_not_staged" | "install_dir_not_writable" | "managed_externally" | "staged_verification_failed"`, D247, D257) |
| 24 | `admin_update_ignore` | POST `/update/ignore` | body `{"version": "0.4.0"}` → `UpdateInfo` (`ignored_version` set, stage removed, `status: "idle"`; `{"version": null}` clears `ignored_version`; a newer version is offered again; bad/empty version → 400 `invalid_request` `details.field = "version"`, D247, D257) |
| 25 | `admin_analytics_query` | GET `/analytics` | query args = `AnalyticsArgs` below → `AnalyticsResponse`; REST `format=csv` or `Accept: text/csv` → CSV (`Content-Type: text/csv; charset=utf-8`, `Content-Disposition: attachment; filename="analytics.csv"`, RFC 4180 CRLF, capped 50,000 rows); MCP always JSON (D251) |
| 26 | `admin_plugins_updates` | GET `/plugins/updates` | — → `PluginsUpdates` (cached DB rows only, no network; `enabled` reflects `[update] enabled`; D265, D266) |
| 27 | `admin_plugins_updates_check` | POST `/plugins/updates/check` | body `{}` → `PluginsUpdates` (single-flight immediate check; one ETag conditional GET per stale registry + `/releases/latest` fallback per GitHub repo; `enabled = false` returns cached rows with `enabled: false` and makes zero network requests; D265) |
| 28 | `admin_plugins_update` | POST `/plugins/{plugin_id}/update` | body `{}` → updated `Plugin`; 404 `not_found`; 409 `conflict` `details.reason` ∈ `no_update | incompatible | update_in_progress | update_disabled`; 502 `install_failed` `details.stage` ∈ `fetch | verify | describe | install`; keeps settings/operator prices/`/data`, refuses on checksum/contract failure keeping the previous plugin (D266) |
| 29 | `admin_plugins_update_all` | POST `/plugins/update-all` | body `{}` → `PluginUpdateAllResult` (dependency-first order, per-plugin outcomes, incompatible skipped, a failure continues; 409 `conflict` `details.reason` ∈ `update_all_in_progress | update_disabled`; D266) |
| 30 | `admin_registries_list` | GET `/registries` | — → `{"items":[Registry]}` (default registry first; D261) |
| 31 | `admin_registries_get` | GET `/registries/{registry_id}` | — → `Registry` (404 `not_found` `details.resource = "registry"`) |
| 32 | `admin_registries_add` | POST `/registries` | body `{"source":"owner/repo" \| "github:owner/repo" \| "https://github.com/owner/repo"}` → `Registry` after a first sync; 400 `invalid_request` `details.field = "source"`; a removed registry re-activates (D261) |
| 33 | `admin_registries_remove` | DELETE `/registries/{registry_id}` | — → `{"id", "state":"removed"}` (a custom registry row is deleted, a default one becomes `state: "removed"` and boot never re-seeds it) |
| 34 | `admin_registries_sync` | POST `/registries/{registry_id}/sync` | body `{}` → `Registry` (an immediate conditional GET; failure keeps the last cached index and reports `sync_error`; 404 gives the push `registry.json` hint) |
| 35 | `admin_registries_plugins` | GET `/registries/{registry_id}/plugins` | — → `{"registry": Registry, "items": [RegistryPlugin]}` (`items` from the cached index; `[]` before a first sync) |
| 36 | `admin_plugin_oauth_start` | POST `/plugins/{plugin_id}/oauth/start` | `OauthStartRequest` → `OauthStartResult`; 400 `invalid_request` (no `oauth` block, unsupported flow/client-auth/scopes), 502 `provider_error` (discovery/DCR/token) |
| 37 | `admin_plugin_oauth_status` | GET `/plugins/{plugin_id}/oauth` | — → `OauthStatus` (lock-free read; lazy device poll when pending; a pending reconnect flow over a valid grant reports `connected: true`, `status: "pending"`, D336; an expired grant is refreshed single-flight or reported `expired`/`needs_reauth` with `last_error`, D300) |
| 38 | `admin_plugin_oauth_complete` | POST `/plugins/{plugin_id}/oauth/complete` | `{redirect_url: string}` → `OauthStatus`; 400 `invalid_request` `details.reason ∈ state\|iss\|expired\|denied\|exchange_failed`, 502 `provider_error` |
| 39 | `admin_plugin_oauth_disconnect` | DELETE `/plugins/{plugin_id}/oauth` | — → `{removed: bool}` idempotent |
| 40 | `admin_plugin_oauth_cancel` | POST `/plugins/{plugin_id}/oauth/cancel` | body `{}` → `{cancelled: bool}` — cancels pending flows without touching an existing grant, idempotent (D336) |

**Install source grammar (D263).** In the `source` field of op 3 and in `[plugins] default`
(which accepts `github:`, `registry:` and local paths):

| form | resolves to |
| --- | --- |
| `https://github.com/<o>/<r>/releases/download/<tag>/<asset>` | key `github:<o>/<r>:<asset>`, version `<tag>` (primary) |
| `https://github.com/<o>/<r>/releases/latest/download/<asset>` | latest tag resolved at install and pinned in `source_ref` |
| `github:<o>/<r>:<tag>:<asset>` | the alias of the release URL above (what `[plugins] default` names) |
| `file:/abs/path.wasm` (`file:///…`, `file://localhost/…`) | key `local:<stem>` (path is literal: no `~`, no percent-decoding); primary |
| `/abs/path.wasm` | alias of `file:/abs/path.wasm` |
| `registry:<id>` | default registry `[registries] default[0]`'s entry `<id>` → derived `github:<registry repo>:<asset>` |
| `registry:<owner>/<repo>:<id>` | that registry's entry `<id>` → derived `github:<owner>/<repo>:<asset>` |

Tags are exact (never rewritten; a 404 adds a `hint`/`example` with the latest tag).
Relative `file:` paths, `http://` GitHub URLs, bad GitHub shapes, missing `.wasm` and wrong
schemes are rejected with `details.field = "source"`, `hint`, `example` and `docs`
(D264). Registry installs verify the entry's `sha256` (and `size_bytes` when present) and
apply the same expected `sha256` map to same-version dependencies in the closure
(`502 install_failed stage = "verify"` on mismatch); the contract gate is 409 `conflict`
`contract_incompatible` / `router_version_too_old`.

**Registry index schema 1 (D261).** `registry.json` at the default branch root of a
registry repo — max 1 MiB, max 256 plugins, unknown fields ignored, `schema` must be `1`
(a newer schema → `invalid registry index: schema N is newer than this router supports
(schema 1) — update atomic-router`):

```json
{
  "schema": 1,
  "name": "atomic-router-plugins",
  "description": "Official atomic-router provider plugins",
  "homepage": "https://github.com/aimlapi/atomic-router-plugins",
  "generated_at": "2026-12-27T00:00:00Z",
  "plugins": [
    {
      "id": "openrouter",
      "name": "OpenRouter",
      "description": "Chat and embedding models via OpenRouter with live pricing.",
      "author": "aimlapi",
      "homepage": "https://openrouter.ai",
      "category": "llm",
      "tags": ["chat", "embedding"],
      "version": "v0.1.0",
      "contract": "0.4.0",
      "min_router_version": "0.5.0",
      "asset": "atomic_router_provider_openrouter.wasm",
      "sha256": "279ee44a580a8bf60d2b8c48c8c2be395abf91a7353d746e054cda5551e8900c",
      "size_bytes": 503891,
      "dependencies": []
    }
  ]
}
```

Field rules: `id` `^[a-z0-9][a-z0-9_]{0,31}$`, unique and equal to the entry's short
plugin name; `name`/`description`/`author` required ≤ 64/≤ 200/≤ 64 chars; optional
`homepage` `https://` ≤ 256, `category` `^[a-z0-9-]{1,32}$`, `tags` ≤ 8 ×
`^[a-z0-9-]{1,24}$`; `version` `^v\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$`; `contract`
`^\d+\.\d+\.\d+$`; optional `min_router_version` SemVer 2.0.0; `asset`
`^atomic_router_provider_[a-z0-9_]+\.wasm$`; `sha256` 64 lowercase hex; optional
`size_bytes`; `dependencies` ≤ 16 ids that must all exist in the same index. The JSON
Schema is `registry.schema.json` in the plugins repo (`registry-gen --validate` mirrors
the same rules).

**Plugin-update shapes (D266).** `Plugin.update` is `PluginUpdate | null` (present on
every `Plugin`: list, get, install, refresh, update):

```
PluginUpdate {
  plugin_key, plugin_id, current_version, version, source,
  contract, compatible: bool, incompatibility?: string,
  requires_contract?, requires_router?, sha256, origin,
  registry?, verified: bool, checked_at, last_error?: {kind, message}
}
PluginsUpdates {
  enabled: bool, checked_at?: int, last_success_at?: int,
  next_check_at?: int, last_error?: object,
  available_count: int, incompatible_count: int,
  items: [PluginUpdate]
}
PluginUpdateOutcome {
  plugin_key, plugin_id, status: "updated" | "skipped" | "failed",
  from_version, to_version, reason?: string | null,
  error?: {code, message, details?} | null
}
PluginUpdateAllResult {
  results: [PluginUpdateOutcome], updated_count: int, failed_count: int
}
```

`origin` is `registry` (with `registry` = registry id) or `github`; `compatible` is
contract equality plus `min_router_version <= current`; `incompatibility` names the failing
gate; `verified` is `sha256 != null` (GitHub candidates hash the downloaded asset at check
time so apply verifies the checked bytes). `PluginUpdateOutcome.reason` carries `incompatible`, `update_in_progress` or `null`.

**Registry shapes (D261).** `Registry` is `{id, kind: "default"|"custom", state:
"active"|"removed", repo, synced_at, last_checked_at, plugin_count, index_sha256,
sync_error, added_at, updated_at}` (never the raw index or ETag; timestamps unix ms).
`RegistryPlugin` is the index entry plus computed fields `installed`, `installed_plugin_id`,
`installed_version`, `update_available`, `compatible`, `router_version_ok`,
`installed_elsewhere`, `installed_elsewhere_plugin_id`.

`Record.entry` (D208) is the first non-null `request_attempts.entry` (the plugin-local tool
entry name, e.g. `jobs_send_resume`, never the hashed `mcp_name`) for `kind = "mcp_tool"`
records and `null` for every other kind or when no attempt has an entry; it is present in
both `admin_records_list` items and `admin_records_get` `request`.

`admin_records_list` counts and budget (D141): `Counts = {requests, tokens_in, tokens_out,
cached_tokens_in, cost_usd, by_model: [{model, requests, cost_usd}], by_alias: [{alias,
requests, cost_usd}], by_plugin: [{plugin_id, requests, cost_usd}]}` summarizes every record
matching the filters (ignoring `limit`/`before`; `by_alias` groups records whose `model` is
an alias key; `by_plugin` groups distinct requests and summed attempt cost per plugin).
`Budget = {budget_usd, period, spent_usd, remaining_usd|null}` (`remaining_usd` null when
`budget_usd = 0`). REST CSV (`?format=csv` or `Accept: text/csv`; `format=json` overrides
Accept; bad `format` → 400 `invalid_request`, `details.field = "format"`) returns every row
matching the filters, ignoring `limit`/`before` pagination, capped at 10,000 rows (D142), as
RFC 4180 CSV with CRLF separators, formula-safe fields (a leading `=`, `+`, `-` or `@` is
prefixed with `'`), header `id,started_at,finished_at,kind,wire_format,model,status,
http_status,latency_ms,tokens_in,tokens_out,cached_tokens_in,cost_usd,error_code,
error_message,attempts,tool_rounds,prompt_tokens_router,prompt_tokens_merged_tools,
prompt_tokens_client`, `Content-Type: text/csv; charset=utf-8`, attachment disposition. CSV
is REST only; the MCP `admin_records_list` returns JSON (CSV columns are unchanged and do
not include `media_output`). Record `prompt_breakdown` (D140) is `null` when no estimate
was stored (non-chat rows, or rows written before migration 0002); estimates are
`ceil(serialized JSON chars / 4)`, not upstream tokenizer counts. `media_output` (D143) is
the JSON array described above for media invocations and `null` for every other record
(including rows written before migration 0003).

Fixed list orders (D109): `admin_plugins_list` by `plugin_key` ascending;
`admin_settings_list` by `plugin_key`, then `name`; `admin_aliases_list` by `alias`;
`admin_models_list` by `name`, ties `plugin_key`, `surface`, `declared_name`;
`admin_records_get` `attempts` by `attempt_index` ascending.

`admin_plugins_install`'s optional `settings` map is validated like `admin_settings_set`
against the described settings (unknown name or bad kind → 400 `invalid_request`,
`details.field`) and written in the pre-hook transaction; an `incompatible` install ignores
it, a failed fresh install discards it, a failed update restores the previous values
(D107). **Multi-key semantics (D141):** a plugin instance is keyed by source identity
(`github:<org>/<repo>:<asset>` or `local:<wasm-stem>`); reinstalling the same key updates
in place and its `settings` map overwrites only the named settings (a second `api_key`
replaces the first — no per-key rotation or request-time key selection). Two keys for one
provider require installing the same wasm under two distinct local file names — two
instances whose same-name models join the price-sorted fallback chain; each attempt's
`plugin_id` records which instance served it. Unknown plugin/alias/model/tool/record row or undeclared setting → 404 `not_found`;
bad query or body values → 400 `invalid_request`; descriptor/skill validation failures on
install or refresh → 400 `invalid_descriptor` / `invalid_skill`; duplicate `mcp_name`/`slug`,
same-descriptor `mcp_name` collision or a reserved router name → 409 `conflict`;
`install_failed` 502 is install-only (`details.stage` ∈ `fetch`, `verify`, `describe`,
`install`, `dependency`, `registry`) and applies to GitHub/registry sources; for a local
`file:/abs/path.wasm` source a fetch/describe failure is 400 `invalid_request`
(`details.field = "source"`, D136, D263). A registry install of an unknown plugin id is
404 `not_found`, a never-synced offline registry 502 `install_failed` `stage = "registry"`, a
contract mismatch 409 `conflict` `details.reason = "contract_incompatible"`, an
unsupported router 409 `conflict` `details.reason = "router_version_too_old"`, and a
sha256/size mismatch 502 `install_failed` `stage = "verify"`. Plugin-update ops: 409
`conflict` `details.reason` ∈ `no_update | incompatible | update_in_progress |
update_all_in_progress | update_disabled`; a failed download/verify/describe/install is
502 `install_failed` and leaves the previous plugin intact. Every install-source failure
carries `details.hint`, `details.example` (when derivable) and `details.docs` (D264).
On refresh, a describe trap/timeout returns 200 `Plugin` with `status = error` (last good
catalog and `described_at` kept, D109); validation failures set `status = error` and return
400/409. Refresh on an `incompatible` plugin returns the record unchanged (200); refresh on
an `error` plugin that now describes successfully sets `status = active` and clears
`status_error` (D99, D105). A dynamic plugin's sync failure or timeout on refresh never
sets `status = error`: the last catalog stays, `sync_error` is set, and the 200 `Plugin`
has `status = active` (D147). Installing a plugin whose declared dependency fails returns
502 `install_failed` with `details.stage = "dependency"` and `details.dependency` (deps
installed earlier in the same call stay, D148); a missing `local:<stem>` dependency is 400
`invalid_request` `details.field = "dependencies"`; a dependency cycle or bad dependency
id is 400 `invalid_descriptor` (`details.errors`). Removing a plugin with installed
dependents is 409 `conflict` with `details.dependents` unless `force = true` (D148). An alias whose target model disappears (remove/refresh) stays
stored and resolves to `unknown_model` 404 until removed or re-pointed; setting a new alias
still requires an existing canonical target (D105).

**OAuth shapes (D272).** Never any token in any op/JSON/log.

```
OauthStatus {
  configured: bool, connected: bool,
  status: "disconnected" | "pending" | "connected" | "needs_reauth" | "failed" | "expired", // D300: connected only while the access token is usable; expired grant → expired/needs_reauth + last_error; D336: a pending reconnect flow over a still-usable grant reports connected: true with status: "pending" and flow
  scope?: string, token_type?: "Bearer", expires_at?: int, connected_at?: int,
  issuer?: string, client_id?: string, redirect_uri?: string, last_error?: string,
  flow?: { flow_id, flow, authorization_url?, user_code?, verification_uri?,
           verification_uri_complete?, expires_at, interval_s? }
}
OauthStartRequest { flow?: "authorization_code"|"device_code"|"client_credentials",
                    open_browser?: bool, scopes?: [string] }
OauthStartResult { flow_id, flow, status: "pending"|"connected", authorization_url?,
                   redirect_uri?, browser_opened?, user_code?, verification_uri?,
                   verification_uri_complete?, interval_s?, expires_at: int }
```

A `Setting` of kind `oauth` always shows `"value": null`; `admin_settings_set` with a
non-null value returns 400 `invalid_request` `details.field = "value"`, message
`oauth settings are set by connecting an account`. The host settings snapshot returns the
plugin's current access token under the `oauth` setting name (refresh single-flight when
`expires_at - now <= refresh_skew_s`); no grant/`needs_reauth`/failed transient refresh →
absent (`last_error` persisted on the grant, D300).

**`#[admin_op]` macro contract** (D37, D63, D93; `crates/control-macros`):
`#[admin_op(mcp = "admin_plugins_get", method = "GET", path = "/plugins/{plugin_id}")]`
on one `async fn(&self, args: Args) -> Result<Output, RouterError>` on `Control`. `Args`
is the single argument struct (`Deserialize + JsonSchema`); each field carries `#[arg(path)]`,
`#[arg(query)]` or `#[arg(body)]` (default: query for GET/DELETE, body for POST/PUT), with
the name and type of the shape table; optional fields are `Option<T>`. The macro generates
the axum route under `/api/v1/admin` (percent-decoded path params, REST bearer check in
`control::auth`), maps extraction failures to 400 `invalid_request`, returns `Ok(Output)` as
the REST JSON body (200), and registers the MCP tool `mcp` (the function's doc comment is the tool `description`,
required, D105) whose input schema is the flat union of the path/query/body fields with the
same JSON result and the `RouterError` mapping above.

The `search_tool` MCP tool (not an admin op) is `{"query": string, "limit"?: 1..50}` → text
content JSON `{"results":[{"name","description","plugin_id","score","price","sort_price"}], "hint"?: string, "update"?: UpdateField}` (`UpdateField` = `{available, current_version, version, staged, release_url, admin_url}`, only when an update is known, D247)
(`price` and `sort_price` are the entry's effective price, D143; `admin_tools_search`
returns the same fields per item without `hint`). Query handling (D104, D204): split
`query` into word tokens, drop stopwords and 1-character tokens (falling back to the raw
tokens when every token was a stopword), and make each token an FTS5 prefix phrase ORed
together (`"imag"* OR "cat"*`), so `"generate an image of a cat"` matches image tools;
empty/whitespace query → `{"results":[]}`; `limit` default 10, values outside 1..50 clamp.
Ranked known-price first (`sort_price` below the unknown sentinel), then `bm25(entries_fts)`
ascending (lower is better; `score` = the raw bm25 value), then `sort_price` ascending,
then `mcp_name` ascending. A zero-result response carries a short `hint` suggesting fewer
or broader words or `tools/list`. `name` is the registered `mcp_name`; `tools/call` also
accepts the provider-qualified `<short>:<local_name>` form and the declared plugin-local
name when no other installed entry has it (D137, D201).

## 7. MCP server (D32, D41, D63, D64, D70, D75, D104)

- **Revision** 2026-07-28 (stateless; protocol version and client capabilities travel per
  request), implemented with `rmcp` 3.17.0, **Streamable HTTP** at
  `http://127.0.0.1:8788/mcp` (`/mcp/` is the same endpoint, D204); any key or none (D15)
  unless `[mcp] require_token = true`, when every `/mcp` request must carry one of
  `[auth] data_tokens` (401 `unauthorized`, D211).
  Server name `atomic-router`, server version = binary version. `initialize` speaks the
  legacy handshake: it echoes `2025-11-25` when offered, and answers `2025-11-25` when a
  client offers `2026-07-28` (that revision has no `initialize`; its `MCP-Protocol-Version:
  2026-07-28` headers/_meta are the normal stateless path, D204). `GET /mcp` and `GET /mcp/`
  answer 405 with `Allow: POST` and a human JSON-RPC `-32601` message (stateless server: no
  server-initiated GET stream, D107, D204).
- **Host allowlist (D135).** `/mcp` accepts loopback Hosts, the specific bound address
  (or non-IP `listen.mcp` hostname), any IP-literal Host on a wildcard bind, and
  `[mcp] allowed_hosts`; other Hosts → 403 `Forbidden: Host header is not allowed`. The
  allowlist is logged at boot. `GET /healthz` and `GET /readyz` on the MCP listener return
  the same status JSON as the other planes, no auth (D136). Anything reaching `/mcp` can
  call all `admin_*` tools unless `[mcp] require_token = true` (D211);
  `admin_settings_list reveal=true` returns plaintext secrets only with the admin bearer
  on the request or `[mcp] reveal_secrets = true` (D135).
- **Capabilities**: `tools` (`listChanged: false` — no change notifications in v1; clients
  re-list after install/remove), `resources` (skills), extension
  `io.modelcontextprotocol/skills`.
- **Streamable-HTTP request headers and `params._meta` (2026-07-28, D120).** A request
  that declares `MCP-Protocol-Version: 2026-07-28` carries the SEP-2243 headers, validated
  by `rmcp` 3.17 against the body (the router adds no validation): `Mcp-Method` equals the
  JSON-RPC `method` for every request (`initialize` may omit it, but a supplied one must
  match), and `Mcp-Name` equals `params.name` for `tools/call` (and `prompts/get`) or
  `params.uri` for `resources/read` (and `resources/subscribe`/`unsubscribe`). A
  `Mcp-Param-*` header is required only for a `tools/call` argument whose tool
  `inputSchema` property carries `x-mcp-header`; no router-owned tool does. Non-initialize
  requests that declare 2026-07-28 also carry `params._meta` with
  `io.modelcontextprotocol/protocolVersion` (equal to the `MCP-Protocol-Version` header)
  and `io.modelcontextprotocol/clientCapabilities`; a `_meta` protocolVersion without the
  header is rejected. Missing or mismatched `Mcp-Method`/`Mcp-Name` → HTTP 400, JSON-RPC
  `-32020` (header mismatch); missing or malformed required `_meta` keys → HTTP 400,
  JSON-RPC `-32602` (`invalid params`). `initialize` is the legacy handshake and needs
  neither headers nor `_meta`. **Streamable HTTP `Accept` header:** every `POST /mcp` must
  send `Accept: application/json, text/event-stream` (both media types) — this is the
  Streamable HTTP spec, enforced by `rmcp`; missing either media type → HTTP 406
  `Not Acceptable: Client must accept both application/json and text/event-stream`. `stateless_protocol_metadata_required` stays false, so a
  request omitting the header is treated as the legacy lifecycle, as are the `2025-11-25`
  and older handshake flows (clients such as Freehand, Claude Code, hermes send their own
  headers and connect fine).
- **`instructions`** (static): names the four bundled skills (`atomic-router`,
  `atomic-router-plugins`, `atomic-router-security`, `add-a-plugin`, D153), says installed
  plugins may declare their own skills listed by `skills/list` under
  `skill://<owner>/<skill>/SKILL.md` (D127), says to read skills via `skills/get` +
  `resources/read`, and points at `search_tool` for tools. Beyond this `instructions`
  field, the only additions to model requests are the catalog tool merge (D88) and the
  configured system-prompt injection (D129). One static update sentence is appended to the
  same `instructions` (both `server/discover` and legacy `initialize`, D247): "Call
  `admin_update_info` to check for a newer router release. If a tool result includes
  `update.available=true`, offer the user to apply it from the Admin UI (or
  `admin_update_apply`)." It also carries the plugin-update sentence (D266): "Call
  `admin_plugins_updates` to list newer contract-compatible plugin versions;
  `admin_plugins_update` / `admin_plugins_update_all` installs them (Admin UI Plugins
  page has the buttons)." No volatile update state lives in `instructions` (it is
  cacheable); the live state travels in the fields below.
- **Update surfacing (D247).** While a newer release or a staged update is known:
  every successful `tools/call` result carries
  `_meta["io.atomic-router/update"] = {"available": true, "version": "0.5.0", "staged":
  true}` (omitted when up to date, never on error results); the JSON text of
  `search_tool` and of `admin_connect_info` gains a top-level `"update"` object
  `{"available": true, "current_version", "version", "staged", "release_url",
  "admin_url"}` (omitted when up to date — zero prompt cost in the common case); no
  other tool output is mutated, and no update footer is appended to tool content. Plugin
  updates surface on every `Plugin` JSON as the `update` field (`PluginUpdate | null`,
  D266) and through the MCP admin tools `admin_plugins_updates`, `_updates_check`,
  `_update` and `_update_all`; `admin_plugins_updates` is optional in the sense that the
  control holds a plugin-updates service only when wired (tests may omit it: the op then
  answers with `enabled: false` and `items: []`).
- **Tools**: `tools/list` is paginated (page size 100; cursor is the last tool name of the
  page; order is preserved across pages, D204) and lists `search_tool` first, then the 40
  `admin_*` tools sorted by name (the op count is dynamic: `1 + admin_ops().len()` plus
  catalog entries), then every catalog entry sorted by `mcp_name` with its
  manifest's `description` and `inputSchema` (object, parsed from the stored JSON text).
  Only the requested page's entry rows are loaded (SQL keyset page `mcp_name > cursor
  LIMIT page+1`, D218); `get_tool(name)` resolves `search_tool`/admin tools in memory and
  otherwise reads one `entries` row by `mcp_name`. Chat `[tools] merge` selects from the
  cached entry metadata (`mcp_name`, `local_name`, `description`, `tags`, keyed by the
  catalog write generation) and parses `input_schema` only for the selected entries
  (≤ `merge_max`, D218). With dynamic catalogs (D147)
  the list can be thousands of entries (monid ~5,300 → ~53 pages); clients that need one
  tool use `search_tool` rather than walking every page. `tools/call` resolves an entry
  by registered `mcp_name`, else a normalized registered name, else a provider-qualified
  `<short>:<local_name>` (`fal:fal_fal-ai_flux_schnell`, D201), else the declared plugin-local
  `manifest.name` when exactly one installed entry has it (D137), and runs it
  (`surface = entry.kind`, `entry = manifest.name`, full opaque envelope, D90). An
  ambiguous declared name → JSON-RPC `-32602` listing the candidate registered names
  (priced/curated first) and a resolvable example (data `{candidates, example}`); no
  match → one lazy refresh when eligible (`described_at` older than
  `refresh_min_interval_ms`, single flight, D99) and retry once, then JSON-RPC `-32602`
  `unknown tool: <name>` with the closest registered names (message `did you mean: …`,
  data `candidates`); `tools/list` and `search_tool` never refresh. Admin tool calls →
  `control` (D79).
- **Router-owned tool names contain no `__`**: `search_tool`, `admin_<resource>_<verb>`;
  plugin tool names always contain `__` (D64), except that hash truncation may drop it
  (D86; collisions are caught by the `mcp_name` UNIQUE key + `conflict`).
- **Skills**: a skill's URI is its `SKILL.md` URI
  `skill://<owner>/<skill>/SKILL.md` (rmcp 3.17's required shape, D113).
  `skills/list` → `{"skills":[Skill]}` and `skills/get` takes
  `{"uri":"skill://<owner>/<skill>/SKILL.md"}` (percent-encoding tolerant) → `{"skill":Skill}`
  (plus rmcp's `resultType`/`ttlMs`/`cacheScope` protocol fields); `Skill =
  {"uri","frontmatter":{"name","description",…},"resources":[{"uri","digest","size"}]}`
  with `digest` = `sha256:` + 64 hex chars. Other files are resources at
  `skill://<owner>/<skill>/<path>` (percent-encoded path); `resources/read` reads any file;
  `resources/list` lists one `SKILL.md` resource per skill. Both `skills/get` and
  `resources/read` also resolve the short `skill://<skill>/<path>` when exactly one owner
  has that skill (D137): `skills/get` returns the requested short URI for the skill,
  `resources/read` returns the canonical content URI. Two owners with the skill name →
  JSON-RPC `-32602` listing the candidate canonical `SKILL.md` URIs; unknown URI/path → an
  error whose message suggests the available canonical `SKILL.md` URIs; a missing path in
  `resources/read` suggests that skill's files, and a non-`.../SKILL.md` path on
  `skills/get` → JSON-RPC `-32602` `unknown skill` suggesting the skill's `SKILL.md` URI. rmcp validates the manifest: the URI is the
  `SKILL.md` URI, the frontmatter name matches the skill segment, and the file list
  contains that exact `SKILL.md` URI (plugin skills failing validation are skipped with a
  WARN). `<owner>` is `router` (bundled) or the plugin slug (`local_<wasm-stem>` or
  `github_<org>_<repo>__<asset>`). Skill names are unique per owner (`skills(plugin_key,
  name)`); two owners may share a name. Bundled skills: `atomic-router`,
  `atomic-router-plugins`, `atomic-router-security`, `add-a-plugin` — embedded in the
  binary, not rows in `skills` (D104, D153); `skills.plugin_key` holds plugin skills only
  (`jobs` on the jobs combo plugin, `hirebase`, `monid`, `atomic-mail-agentic`).

## 8. Request record shape (D68, D85, D105)

One `requests` row per client operation that reaches a provider or runs a catalog tool:
standardized API calls (chat, decision, audio, embedding, images; one row per realtime
session) and MCP `tools/call` on a catalog entry. Failover attempts, tool-resolution model rounds, tool
runs, one attempt row per attempted realtime target (D100) and one attempt row per nested
`call-plugin` invocation (D148) are `request_attempts` rows on the same request; nested
attempts use the dependency's `plugin_id`, its `entry`/`provider_model`, status, latency,
tokens, usage and cost, with `attempt_index` allocated in occurrence order from the same
per-request counter (the outer attempt row is written first) and `kind = "model"` for a
nested standardized surface (decision included). A failed nested call still writes its
attempt row and does not by itself fail the outer call. Request-level token and cost
columns are the sum over its attempt rows; `attempts` is the number of attempt rows
(D105).
`tools/list`, `search_tool`, skills, admin operations are not recorded. `id` is UUIDv7 and
is also the `X-Request-Id` response header. **`X-Request-Id` scope** (D68, D105): `ingress`
allocates a UUIDv7 for every data-plane request (all routes, including `/v1/models` and
error responses) and `mcp` allocates one for every `tools/call`; the header is on that HTTP
response (the 101 for realtime included). When a `requests` row is written its `id` equals
the header; otherwise the header is a fresh UUIDv7 with no row. Admin REST responses and
other MCP methods carry no `X-Request-Id`. Data-plane error responses whose error carries
`details.provider` (upstream pass-through errors) also set
`X-Atomic-Router-Provider: <plugin_id>` (D203), and chat responses carry
`X-Atomic-Router-Merged-Tools: <n>` — the number of catalog tools merged into the request
(D205). No prompt or response content is stored —
except the extracted media output URLs and metadata (`media_output`, §6) on records of
media invocations: MCP `tools/call` on a media entry, `POST /v1/images/generations`, and
media entries invoked by the chat tool loop (last media output wins across tool rounds);
`error_message` is ≤ 512 chars and never contains a secret. Chat records also carry
`prompt_breakdown` (D140): estimated tokens (`ceil(serialized JSON chars / 4)`) of the
injected router system message (`router_prompt`), the catalog-added tool objects
(`merged_tools`) and the decoded client payload before router additions (`client`); these
are estimates, not upstream tokenizer counts, and are `null` for non-chat rows. A request
rejected by the spend budget is recorded as an error row with `http_status = 429`,
`error_code = budget_exceeded` and zero attempts (D141). A full `telemetry_queue`
(1024) drops the record, never blocks a request, increments the drop counter, and logs the
WARN line `telemetry drop: queue full dropped=<n>` (`n` = total records dropped since
start; D55, D89, D109).

## 9. Defaults at a glance

| thing | default | ADR |
| --- | --- | --- |
| data / MCP / admin ports | 8787 / 8788 / 8789 on 127.0.0.1 (port 0 = OS-assigned; busy port → same host OS-assigned + WARN, D180) | D71, D82 |
| managed directory | `~/.atomic-router` | D71 |
| database | `~/.atomic-router/router.sqlite3` | D71 |
| timeouts | `keepalive_ms` 15000 (0 or 1000..=300000), `first_event_ms` 2700000, `idle_ms` 2700000, `nonstream_ms` 1200000, `total_ms` 0 (unlimited; was 600000 before D248), `tool_run_ms` 60000, `media_ms` 300000, `decision_ms` 30000, `audio_ms` 300000, `embedding_ms` 30000, `realtime_idle_s` 300, `realtime_max_s` 3600, `describe_ms` 30000 (D297), `install_ms` 30000, `sync_ms` 2700000 (45 min, D297), `registry_sync_ms` 15000 (1000..=120000), `connect_ms` 10000, `allow_request_override` false; 0 disables, max 30 days (scopes, keepalive frames and overrides in §2) | D59, D82, D147, D248, D261, D297 |
| limits | `max_instances` 64, `max_realtime_sessions` 16, `body_limit_bytes` 10485760, `max_plugin_bytes` 67108864, `telemetry_queue` 1024, `tool_rounds` 5, `cpu_budget_ms` 120000, `memory_mib` 512, `refresh_min_interval_ms` 10000, `catalog_check_interval_s` 60 (0 = background sync loop off), `rate_limit_rpm` 0, `budget_usd` 0.0 (unlimited), `budget_period` `"month"`, `wasm_bytes_cache_mib` 128, `component_cache_max` 128, `component_cache_bytes_mib` 256, `precompiled_cache` true, `precompiled_cache_mib` 512, `descriptor_sweep_interval_s` 300, `catalog_sync_concurrency` 4, `wasm_pooling` false | D59, D61, D77, D82, D136, D141, D147, D267–D269 |
| catalog tool merge | `[tools] merge = "matching"`, `merge_max = 32` (`all` / `matching` / `off`; at most `merge_max` entries after filtering, 0 = uncapped; `X-Atomic-Router-Merged-Tools` header) | D88, D140, D147, D205 |
| descriptor caps | ≤ 8192 models, ≤ 8192 entries, ≤ 16 KiB `input_schema` per entry (entry-named error), ≤ 16 tags per entry (≤ 64 chars each), ≤ 64 settings, ≤ 64 hosts, ≤ 16 skills, ≤ 16 dependencies, ≤ 64 MiB descriptor JSON (`MAX_DESCRIPTOR_BYTES`; was 16 MiB) | D84, D147, D148, D293, D297 |
| dynamic catalog | `catalog_ttl_s = 0` (static; plugins that sync set 86400), background check every 60 s, `sync_ms` 2700000 (45 min; plugins are sequential inside one sync), snapshot `schema_version: 2` (v1 falls back to baseline); OAuth connect wakes sync | D147, D292, D297, D300 |
| retention | raw records 30 days (`budget_period = "total"` sums retained records only, so retention bounds the total window); analytics rollups 400 days (`[telemetry] analytics_retention_days`, 0 = forever) | D68, D141, D251 |
| default plugins | `[plugins] default` = the aimlapi plugin only (`github:aimlapi/atomic-router:v0.7.0:atomic_router_provider_aimlapi.wasm`); the other seven plugins (`openrouter`, `fal`, `monid`, `hirebase`, `atomic-mail-agentic`, `jev`, `jobs`; API-key `atomic-mail` removed) live in the default registry `github:aimlapi/atomic-router-plugins` (v0.2.0, contract 0.4.0, `min_router_version 0.6.0`) and are installed by the user | D249, D260, D261, D273, D301, D302 |
| registries | `[registries] default = ["github:aimlapi/atomic-router-plugins"]` (boot-seeded; `[0]` is the default for `registry:<id>`), `sync_interval_s = 21600` (0 = manual, else 3600..=604800); background loop checks every 60 s; `registry_sync_ms = 15000`; index max 1 MiB, ≤ 256 plugins | D261 |
| update | `[update] enabled = true`, `check_interval_s = 86400` (0 = manual, else 3600..=604800), `plugin_check_interval_s = 21600` (0 = manual, else 3600..=604800), `channel = "stable"`, `repo = "aimlapi/atomic-router"`, `update_plugins = true` (refreshes installed plugins pinned to this repo's old tag; e.g. pre-0.3.0-contract wasms), `drain_timeout_s = 10`, `minisign_pubkey = ""` (built-in Ed25519 key); state under `<managed_dir>/updates/`; `enabled = false` also disables plugin update checks/applies (D265) | D247, D257, D265 |
| plugin updates | registry index is the version source (ETag conditional GET; `github:` falls back to `/releases/latest` per repo), `local:` never; offered when newer + exact contract + `min_router_version <= current`; manual apply only (ops 26–29); settings, operator prices and `/data` preserved; offline backoff 1 h → 24 h ±10 % | D265, D266 |
| usage telemetry | **planned, v0.5.0 sends nothing** (D255): reserved `[telemetry]` keys `enabled = true`, `endpoint = "https://api.aimlapi.com/v1/oss/telemetry"`, `key = ""` (public write token, empty = inactive), `format = "json"`, `interval_s = 86400`, `timeout_s = 10`; `DO_NOT_TRACK=1` / `ATOMIC_ROUTER_NO_TELEMETRY=1` disable; `telemetry.json` 0600; §2 planned subsection | D250, D255 |
| MCP tool name limit | 64 chars, `[a-z0-9_-]` | D64 |
| tool/skill name resolution | registered `mcp_name`; provider-qualified `<short>:<local_name>`; unique declared name; unique `skill://<skill>/SKILL.md` | D137, D201 |
| skills | ≤ 16 per plugin; ≤ 32 files, ≤ 128 KiB per skill; 4 router-bundled skills ≤ 64 KiB total | D65, D153, D212, D238 |
| admin ops | 40 (20 + 4 update + 1 analytics + 5 oauth + 4 plugin updates + 6 registries); telemetry ops are planned (D255) | D63, D190, D247, D251, D255, D261, D266, D272 |
| MCP reveal over MCP | masked unless admin bearer or `[mcp] reveal_secrets = true` | D135 |
| MCP Host allowlist | loopback + bound IP + `[mcp] allowed_hosts`; any IP literal on a wildcard bind | D135 |
| MCP spend budget | `[limits] budget_usd`/`budget_period` applies to priced catalog `tools/call` entries too; zero-price entries bypass the cap | D215, D245 |
| MCP token auth | `[mcp] require_token = false` (any-key); `true` requires `[auth] data_tokens` non-empty and a matching Bearer/x-api-key token on every `/mcp` request | D211 |
| data-plane auth / rate limit / CORS | `[auth] data_tokens = []` (any key), `[limits] rate_limit_rpm = 0` (unlimited), `[cors] allowed_origins = []` (no CORS headers); rate limit and CORS also apply to `/mcp` | D136, D226 |
| admin token | 32 random bytes hex, mode 0600, min 32 chars, constant-time, live rotation; re-read fails closed on missing/empty/invalid file (401 + WARN) | D69, D136, D222 |
| descriptor `hosts` | `host[:port]` (any scheme) or `http://`/`https://`/`ws://`/`wss://` + `host[:port]` (that scheme required) | D225 |
| oauth | `[oauth] open_browser = true`, `flow_timeout_s = 600` (60..=3600), `refresh_skew_s = 60` (0..=600), `redirect_uri = ""` (bound admin port `/oauth/callback`); callback route `GET /oauth/callback` on the admin listener (no bearer) | D271, D272 |
| install sources | primary `https://github.com/<o>/<r>/releases/download/<tag>/<asset>` and `file:/abs/path.wasm`; aliases `github:<o>/<r>:<tag>:<asset>`, `/abs/path.wasm`; `…/releases/latest/download/<asset>` pinned at install; `registry:<id>` / `registry:<o>/<r>:<id>`; tags exact | D263 |
| state files | `router.sqlite3` + `-wal`/`-shm` + `admin.token` + `config.toml` + `run.json` + `updates/state.json` + update downloads + `registries` + `plugin_updates`/`plugin_update_meta`/`plugin_source_tags` + `oauth_grants`/`oauth_flows`/`oauth_configs` + `plugins.descriptor_hash`/`descriptor_json` rows + `module.wasm` + `/data` files + logs mode 0600 (staged/previous update binaries 0755); the Wasmtime precompiled cache lives under `<managed_dir>/cache/wasmtime` (0700 tree); `telemetry.json` is planned (D255); state/plugin/data/log/updates directories mode 0700; process `umask(0o077)` | D135, D199, D247, D261, D265, D267, D268, D271 |
| runtime address file | `<managed_dir>/run.json` `{pid, started_at, data, mcp, admin, version}` (actual bound addresses), removed on clean shutdown | D196 |
| service unit | launchd label `com.aimlapi.atomic-router.<8 hex of canonical config path>`; `EnvironmentVariables` HOME/PATH; `Umask 0077`; status from `run.json` + `/healthz` | D182, D197 |
| ops endpoints | `/healthz`, `/readyz` all listeners; `/metrics` admin listener; no auth | D136 |
