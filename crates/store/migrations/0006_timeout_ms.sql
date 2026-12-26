-- 0006_timeout_ms.sql (D248): optional per-entry attempt timeout in milliseconds.
ALTER TABLE models ADD COLUMN timeout_ms INTEGER;
ALTER TABLE entries ADD COLUMN timeout_ms INTEGER;
