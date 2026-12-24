-- 0003_media_output.sql (D143): media output URLs/metadata (JSON array) for records written
-- by media entry invocations (MCP tools/call on a media entry, /v1/images/generations, and
-- media calls inside the chat tool loop). NULL for other records.
ALTER TABLE requests ADD COLUMN media_output TEXT;
