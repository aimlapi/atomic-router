//! Plugin update state: cached per-plugin update candidates, the check schedule and the
//! GitHub fallback tag cache (D265, D266; data-shapes §1, migration 0008).

use rusqlite::OptionalExtension;
use rusqlite::params;

use crate::{Db, Result};

const SELECT_UPDATE: &str = "SELECT plugin_key, available_version, source, contract, sha256, compatible, incompatibility, requires_router, origin, registry, checked_at, last_error FROM plugin_updates";

/// One cached newer-version candidate for an installed plugin (`plugin_updates` row).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginUpdateRow {
    pub plugin_key: String,
    pub available_version: String,
    /// Candidate install id (`github:<org>/<repo>:<tag>:<asset>`).
    pub source: String,
    /// Candidate declared contract; `None` = unknown (verified after download).
    pub contract: Option<String>,
    /// Candidate asset sha256 hex when the index declares it.
    pub sha256: Option<String>,
    pub compatible: bool,
    /// `contract_mismatch` | `router_too_old` | `None`.
    pub incompatibility: Option<String>,
    /// Candidate `min_router_version` when declared.
    pub requires_router: Option<String>,
    /// `registry` | `github`.
    pub origin: String,
    /// Registry id when `origin = registry`.
    pub registry: Option<String>,
    /// Unix ms of the check that produced the row.
    pub checked_at: i64,
    /// JSON `{at, kind, message}` of the last failed apply; `None` when none.
    pub last_error: Option<String>,
}

impl PluginUpdateRow {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            plugin_key: row.get(0)?,
            available_version: row.get(1)?,
            source: row.get(2)?,
            contract: row.get(3)?,
            sha256: row.get(4)?,
            compatible: row.get::<_, i64>(5)? != 0,
            incompatibility: row.get(6)?,
            requires_router: row.get(7)?,
            origin: row.get(8)?,
            registry: row.get(9)?,
            checked_at: row.get(10)?,
            last_error: row.get(11)?,
        })
    }
}

/// The single-row check schedule (`plugin_update_meta`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PluginUpdateMeta {
    pub checked_at: Option<i64>,
    pub last_success_at: Option<i64>,
    pub failures: i64,
    pub next_check_at: Option<i64>,
    /// JSON `{at, kind, message, retry_at}` of the last failed check.
    pub last_error: Option<String>,
}

/// One cached GitHub fallback tag (`plugin_source_tags`), per release asset (D344).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginSourceTag {
    pub org: String,
    pub repo: String,
    pub asset: String,
    pub tag: String,
    pub checked_at: i64,
}

impl Db {
    /// Upserts one update candidate row.
    pub fn upsert_plugin_update(&self, row: &PluginUpdateRow) -> Result<()> {
        let conn = self.lock();
        upsert_plugin_update_conn(&conn, row)
    }

    /// Reads the cached candidate for one plugin key.
    pub fn get_plugin_update(&self, plugin_key: &str) -> Result<Option<PluginUpdateRow>> {
        let conn = self.lock();
        let sql = format!("{SELECT_UPDATE} WHERE plugin_key = ?1");
        Ok(conn
            .query_row(&sql, params![plugin_key], PluginUpdateRow::from_row)
            .optional()?)
    }

    /// Every cached candidate ordered by `plugin_key` ascending (D109).
    pub fn all_plugin_updates(&self) -> Result<Vec<PluginUpdateRow>> {
        let conn = self.lock();
        let sql = format!("{SELECT_UPDATE} ORDER BY plugin_key ASC");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], PluginUpdateRow::from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Deletes one candidate row.
    pub fn delete_plugin_update(&self, plugin_key: &str) -> Result<bool> {
        let conn = self.lock();
        Ok(conn.execute(
            "DELETE FROM plugin_updates WHERE plugin_key = ?1",
            params![plugin_key],
        )? > 0)
    }

    /// Replaces the whole candidate set in one transaction: rows absent from `rows` are
    /// deleted (plugins now up to date / local / removed), the rest upserted. A row whose
    /// `source` and `available_version` match the existing row keeps its `last_error`.
    pub fn replace_plugin_update_candidates(&self, rows: &[PluginUpdateRow]) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let existing: Vec<(String, String, String, Option<String>)> = {
            let mut stmt = tx.prepare(
                "SELECT plugin_key, source, available_version, last_error FROM plugin_updates",
            )?;
            let mapped = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            })?;
            mapped.collect::<rusqlite::Result<_>>()?
        };
        let keys: std::collections::HashSet<&str> =
            rows.iter().map(|row| row.plugin_key.as_str()).collect();
        for (key, _, _, _) in &existing {
            if !keys.contains(key.as_str()) {
                tx.execute(
                    "DELETE FROM plugin_updates WHERE plugin_key = ?1",
                    params![key],
                )?;
            }
        }
        for row in rows {
            let preserved = existing
                .iter()
                .find(|(key, source, version, _)| {
                    *key == row.plugin_key
                        && *source == row.source
                        && *version == row.available_version
                })
                .and_then(|(_, _, _, last_error)| last_error.clone());
            let mut stored = row.clone();
            if stored.last_error.is_none() {
                stored.last_error = preserved;
            }
            upsert_plugin_update_conn(&tx, &stored)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Records (or clears) the last failed apply for one candidate row.
    pub fn set_plugin_update_error(&self, plugin_key: &str, error: Option<&str>) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "UPDATE plugin_updates SET last_error = ?2 WHERE plugin_key = ?1",
            params![plugin_key, error],
        )?;
        Ok(())
    }

    /// Reads the check schedule row (defaults when absent).
    pub fn get_plugin_update_meta(&self) -> Result<PluginUpdateMeta> {
        let conn = self.lock();
        Ok(conn
            .query_row(
                "SELECT checked_at, last_success_at, failures, next_check_at, last_error FROM plugin_update_meta WHERE id = 1",
                [],
                |row| {
                    Ok(PluginUpdateMeta {
                        checked_at: row.get(0)?,
                        last_success_at: row.get(1)?,
                        failures: row.get(2)?,
                        next_check_at: row.get(3)?,
                        last_error: row.get(4)?,
                    })
                },
            )
            .optional()?
            .unwrap_or_default())
    }

    /// Writes the check schedule row.
    pub fn save_plugin_update_meta(&self, meta: &PluginUpdateMeta) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT INTO plugin_update_meta (id, checked_at, last_success_at, failures, next_check_at, last_error)
             VALUES (1, ?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(id) DO UPDATE SET
               checked_at = excluded.checked_at,
               last_success_at = excluded.last_success_at,
               failures = excluded.failures,
               next_check_at = excluded.next_check_at,
               last_error = excluded.last_error",
            params![
                meta.checked_at,
                meta.last_success_at,
                meta.failures,
                meta.next_check_at,
                meta.last_error.as_deref(),
            ],
        )?;
        Ok(())
    }

    /// Reads the cached GitHub fallback tag for `(org, repo, asset)`.
    pub fn get_plugin_source_tag(
        &self,
        org: &str,
        repo: &str,
        asset: &str,
    ) -> Result<Option<PluginSourceTag>> {
        let conn = self.lock();
        Ok(conn
            .query_row(
                "SELECT org, repo, asset, tag, checked_at FROM plugin_source_tags WHERE org = ?1 AND repo = ?2 AND asset = ?3",
                params![org, repo, asset],
                |row| {
                    Ok(PluginSourceTag {
                        org: row.get(0)?,
                        repo: row.get(1)?,
                        asset: row.get(2)?,
                        tag: row.get(3)?,
                        checked_at: row.get(4)?,
                    })
                },
            )
            .optional()?)
    }

    /// Upserts the cached GitHub fallback tag for `(org, repo, asset)`.
    pub fn upsert_plugin_source_tag(
        &self,
        org: &str,
        repo: &str,
        asset: &str,
        tag: &str,
        checked_at: i64,
    ) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT INTO plugin_source_tags (org, repo, asset, tag, checked_at) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(org, repo, asset) DO UPDATE SET tag = excluded.tag, checked_at = excluded.checked_at",
            params![org, repo, asset, tag, checked_at],
        )?;
        Ok(())
    }
}

fn upsert_plugin_update_conn(conn: &rusqlite::Connection, row: &PluginUpdateRow) -> Result<()> {
    conn.execute(
        "INSERT INTO plugin_updates (plugin_key, available_version, source, contract, sha256, compatible, incompatibility, requires_router, origin, registry, checked_at, last_error)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
         ON CONFLICT(plugin_key) DO UPDATE SET
           available_version = excluded.available_version,
           source = excluded.source,
           contract = excluded.contract,
           sha256 = excluded.sha256,
           compatible = excluded.compatible,
           incompatibility = excluded.incompatibility,
           requires_router = excluded.requires_router,
           origin = excluded.origin,
           registry = excluded.registry,
           checked_at = excluded.checked_at,
           last_error = excluded.last_error",
        params![
            &row.plugin_key,
            &row.available_version,
            &row.source,
            row.contract.as_deref(),
            row.sha256.as_deref(),
            i64::from(row.compatible),
            row.incompatibility.as_deref(),
            row.requires_router.as_deref(),
            &row.origin,
            row.registry.as_deref(),
            row.checked_at,
            row.last_error.as_deref(),
        ],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rows::PluginRow;
    use atomic_router_shared::surface::{PluginSource, PluginStatus};

    fn temp_db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Db::open(&dir.path().join("router.sqlite3")).expect("open");
        (dir, db)
    }

    fn plugin(key: &str) -> PluginRow {
        PluginRow {
            id: key.to_string(),
            plugin_key: key.to_string(),
            slug: key.replace(':', "_"),
            source: PluginSource::Github,
            source_ref: key.to_string(),
            version: Some("v1.0.0".to_string()),
            sha256: "ab".to_string(),
            status: PluginStatus::Active,
            status_error: None,
            contract: "atomic-router:provider@0.4.0".to_string(),
            hosts: vec![],
            installed_at: 1,
            updated_at: 1,
            described_at: 1,
            dependencies: vec![],
            catalog_ttl_s: 0,
            synced_at: 0,
            sync_error: None,
            descriptor_hash: String::new(),
            descriptor_json: None,
        }
    }

    fn row(key: &str, version: &str) -> PluginUpdateRow {
        PluginUpdateRow {
            plugin_key: key.to_string(),
            available_version: version.to_string(),
            source: format!("github:org/repo:{version}:asset.wasm"),
            contract: Some("atomic-router:provider@0.4.0".to_string()),
            sha256: None,
            compatible: true,
            incompatibility: None,
            requires_router: None,
            origin: "registry".to_string(),
            registry: Some("github:org/registry".to_string()),
            checked_at: 10,
            last_error: None,
        }
    }

    #[test]
    fn plugin_updates_round_trip_and_cascade() {
        let (_dir, db) = temp_db();
        db.insert_plugin(&plugin("github:org/repo:asset.wasm"))
            .unwrap();
        let update = row("github:org/repo:asset.wasm", "v2.0.0");
        db.upsert_plugin_update(&update).unwrap();
        let loaded = db
            .get_plugin_update("github:org/repo:asset.wasm")
            .unwrap()
            .unwrap();
        assert_eq!(loaded, update);
        db.set_plugin_update_error("github:org/repo:asset.wasm", Some("{\"kind\":\"other\"}"))
            .unwrap();
        let loaded = db
            .get_plugin_update("github:org/repo:asset.wasm")
            .unwrap()
            .unwrap();
        assert_eq!(loaded.last_error.as_deref(), Some("{\"kind\":\"other\"}"));

        // Replacing with a same-version candidate keeps last_error; a new version clears it.
        db.replace_plugin_update_candidates(&[row("github:org/repo:asset.wasm", "v2.0.0")])
            .unwrap();
        assert_eq!(
            db.get_plugin_update("github:org/repo:asset.wasm")
                .unwrap()
                .unwrap()
                .last_error
                .as_deref(),
            Some("{\"kind\":\"other\"}")
        );
        db.replace_plugin_update_candidates(&[row("github:org/repo:asset.wasm", "v3.0.0")])
            .unwrap();
        assert_eq!(
            db.get_plugin_update("github:org/repo:asset.wasm")
                .unwrap()
                .unwrap()
                .last_error,
            None
        );

        // Removing the plugin cascades its update row away.
        db.delete_plugin("github:org/repo:asset.wasm").unwrap();
        assert!(
            db.get_plugin_update("github:org/repo:asset.wasm")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn plugin_update_meta_and_source_tags_round_trip() {
        let (_dir, db) = temp_db();
        assert_eq!(
            db.get_plugin_update_meta().unwrap(),
            PluginUpdateMeta::default()
        );
        let meta = PluginUpdateMeta {
            checked_at: Some(100),
            last_success_at: Some(100),
            failures: 0,
            next_check_at: None,
            last_error: None,
        };
        db.save_plugin_update_meta(&meta).unwrap();
        assert_eq!(db.get_plugin_update_meta().unwrap(), meta);
        let failed = PluginUpdateMeta {
            failures: 1,
            next_check_at: Some(200),
            last_error: Some("{}".to_string()),
            ..meta
        };
        db.save_plugin_update_meta(&failed).unwrap();
        assert_eq!(db.get_plugin_update_meta().unwrap(), failed);

        assert_eq!(
            db.get_plugin_source_tag("org", "repo", "asset.wasm")
                .unwrap(),
            None
        );
        db.upsert_plugin_source_tag("org", "repo", "asset.wasm", "v1", 5)
            .unwrap();
        db.upsert_plugin_source_tag("org", "repo", "asset.wasm", "v2", 9)
            .unwrap();
        let tag = db
            .get_plugin_source_tag("org", "repo", "asset.wasm")
            .unwrap()
            .unwrap();
        assert_eq!((tag.tag.as_str(), tag.checked_at), ("v2", 9));
        assert_eq!(tag.asset, "asset.wasm");
        // The cache is per asset (D344): another asset of the same repo is independent.
        assert_eq!(
            db.get_plugin_source_tag("org", "repo", "other.wasm")
                .unwrap(),
            None
        );
        db.upsert_plugin_source_tag("org", "repo", "other.wasm", "other-v0.1.0", 7)
            .unwrap();
        let other = db
            .get_plugin_source_tag("org", "repo", "other.wasm")
            .unwrap()
            .unwrap();
        assert_eq!(other.tag, "other-v0.1.0");
    }
}
