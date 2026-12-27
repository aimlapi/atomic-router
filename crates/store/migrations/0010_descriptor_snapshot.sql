ALTER TABLE plugins ADD COLUMN descriptor_hash TEXT NOT NULL DEFAULT '';
ALTER TABLE plugins ADD COLUMN descriptor_json TEXT;
CREATE INDEX IF NOT EXISTS plugins_due_sync ON plugins(status, catalog_ttl_s, synced_at);
