-- 0004_dynamic_catalogs_dependencies.sql (D147, D148): dynamic catalog sync state and
-- declared plugin dependencies on the plugin row. No table is added; nested dependency
-- calls reuse request_attempts.
ALTER TABLE plugins ADD COLUMN dependencies TEXT NOT NULL DEFAULT '[]';
ALTER TABLE plugins ADD COLUMN catalog_ttl_s INTEGER NOT NULL DEFAULT 0;
ALTER TABLE plugins ADD COLUMN synced_at INTEGER NOT NULL DEFAULT 0;
ALTER TABLE plugins ADD COLUMN sync_error TEXT;
