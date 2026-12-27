-- 0011_fts_meta.sql (D298): small key/value meta table; `fts_schema_version` tracks the
-- `entries_fts` schema version so boot rebuilds FTS only when it was bumped or the FTS row
-- count differs from `entries`.
CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
INSERT OR IGNORE INTO meta (key, value) VALUES ('fts_schema_version', '1');
