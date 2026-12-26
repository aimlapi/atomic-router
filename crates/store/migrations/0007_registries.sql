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
