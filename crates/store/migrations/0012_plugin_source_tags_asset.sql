-- Per-plugin releases (D344): the GitHub fallback tag cache is per release asset
-- (`atomic_router_provider_<id>.wasm`), not per repository.
CREATE TABLE plugin_source_tags_new (
  org        TEXT NOT NULL,
  repo       TEXT NOT NULL,
  asset      TEXT NOT NULL,
  tag        TEXT NOT NULL,
  checked_at INTEGER NOT NULL,
  PRIMARY KEY (org, repo, asset)
);
INSERT INTO plugin_source_tags_new (org, repo, asset, tag, checked_at)
  SELECT org, repo, '', tag, checked_at FROM plugin_source_tags;
DROP TABLE plugin_source_tags;
ALTER TABLE plugin_source_tags_new RENAME TO plugin_source_tags;
