-- 0008_plugin_updates.sql: cached plugin update candidates, the check schedule and the
-- GitHub fallback tag cache (D265, D266; data-shapes §1).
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
