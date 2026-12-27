//! Registry rows and plugin registry provenance (data-shapes §6, migration 0007, D261).

use rusqlite::OptionalExtension;
use rusqlite::params;

use crate::{Db, Result};

/// One plugin registry row; `kind` is `default` | `custom`, `state` is `active` | `removed`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryRow {
    pub id: String,
    pub kind: String,
    pub state: String,
    pub repo: String,
    pub index_json: Option<String>,
    pub etag: Option<String>,
    pub index_sha256: Option<String>,
    pub plugin_count: i64,
    pub synced_at: i64,
    pub last_checked_at: i64,
    pub sync_error: Option<String>,
    pub added_at: i64,
    pub updated_at: i64,
}

const COLUMNS: &str = "id, kind, state, repo, index_json, etag, index_sha256, plugin_count, synced_at, last_checked_at, sync_error, added_at, updated_at";

fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RegistryRow> {
    Ok(RegistryRow {
        id: row.get(0)?,
        kind: row.get(1)?,
        state: row.get(2)?,
        repo: row.get(3)?,
        index_json: row.get(4)?,
        etag: row.get(5)?,
        index_sha256: row.get(6)?,
        plugin_count: row.get(7)?,
        synced_at: row.get(8)?,
        last_checked_at: row.get(9)?,
        sync_error: row.get(10)?,
        added_at: row.get(11)?,
        updated_at: row.get(12)?,
    })
}

impl RegistryRow {
    pub fn is_active(&self) -> bool {
        self.state == "active"
    }

    pub fn is_default(&self) -> bool {
        self.kind == "default"
    }
}

impl Db {
    pub fn get_registry(&self, id: &str) -> Result<Option<RegistryRow>> {
        let conn = self.lock();
        Ok(conn
            .query_row(
                &format!("SELECT {COLUMNS} FROM registries WHERE id = ?1"),
                params![id],
                from_row,
            )
            .optional()?)
    }

    /// Every registry row: default kind first, then by `added_at`, `id`.
    pub fn list_registries(&self) -> Result<Vec<RegistryRow>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM registries ORDER BY CASE kind WHEN 'default' THEN 0 ELSE 1 END, added_at ASC, id ASC"
        ))?;
        let rows = stmt.query_map([], from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn insert_registry(&self, row: &RegistryRow) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT INTO registries (id, kind, state, repo, index_json, etag, index_sha256, plugin_count, synced_at, last_checked_at, sync_error, added_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                &row.id,
                &row.kind,
                &row.state,
                &row.repo,
                &row.index_json,
                &row.etag,
                &row.index_sha256,
                row.plugin_count,
                row.synced_at,
                row.last_checked_at,
                &row.sync_error,
                row.added_at,
                row.updated_at,
            ],
        )?;
        Ok(())
    }

    /// Inserts a default registry row when no row with that id exists yet; a `removed` row
    /// stays removed (returns `false` when a row already existed).
    pub fn seed_registry_if_absent(
        &self,
        id: &str,
        repo: &str,
        kind: &str,
        now: i64,
    ) -> Result<bool> {
        let conn = self.lock();
        let inserted = conn.execute(
            "INSERT OR IGNORE INTO registries (id, kind, state, repo, added_at, updated_at) VALUES (?1, ?2, 'active', ?3, ?4, ?4)",
            params![id, kind, repo, now],
        )?;
        Ok(inserted > 0)
    }

    /// Re-activates a `removed` row (custom add of a previously removed registry).
    pub fn reactivate_registry(&self, id: &str, now: i64) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "UPDATE registries SET state = 'active', updated_at = ?2 WHERE id = ?1",
            params![id, now],
        )?;
        Ok(())
    }

    /// Marks a row `removed` (default registries stay as rows; boot never re-seeds them).
    pub fn set_registry_removed(&self, id: &str, now: i64) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "UPDATE registries SET state = 'removed', updated_at = ?2 WHERE id = ?1",
            params![id, now],
        )?;
        Ok(())
    }

    pub fn delete_registry(&self, id: &str) -> Result<bool> {
        let conn = self.lock();
        let removed = conn.execute("DELETE FROM registries WHERE id = ?1", params![id])? > 0;
        Ok(removed)
    }

    /// Records a successful index fetch: body, etag, sha256, plugin count, timestamps, and
    /// clears `sync_error` in one update.
    #[allow(clippy::too_many_arguments)]
    pub fn set_registry_sync_success(
        &self,
        id: &str,
        index_json: &str,
        etag: Option<&str>,
        index_sha256: &str,
        plugin_count: i64,
        now: i64,
    ) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "UPDATE registries SET index_json = ?2, etag = ?3, index_sha256 = ?4, plugin_count = ?5, synced_at = ?6, last_checked_at = ?6, sync_error = NULL, updated_at = ?6 WHERE id = ?1",
            params![id, index_json, etag, index_sha256, plugin_count, now],
        )?;
        Ok(())
    }

    /// Records a 304 Not Modified: bumps `last_checked_at`, clears `sync_error`, keeps body.
    pub fn set_registry_not_modified(&self, id: &str, now: i64) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "UPDATE registries SET last_checked_at = ?2, sync_error = NULL, updated_at = ?2 WHERE id = ?1",
            params![id, now],
        )?;
        Ok(())
    }

    /// Records a failed sync; keeps the last good index body.
    pub fn set_registry_sync_error(&self, id: &str, message: &str, now: i64) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "UPDATE registries SET last_checked_at = ?2, sync_error = ?3, updated_at = ?2 WHERE id = ?1",
            params![id, now, message],
        )?;
        Ok(())
    }

    /// Copies operator setting values and operator price overrides from `from_key` to
    /// `to_key` where the destination declares the same setting/model/entry (D261
    /// `replace`); plugin-declared prices/defaults of the new plugin are kept.
    pub fn migrate_plugin_operator_state(
        &self,
        from_key: &str,
        to_key: &str,
        now: i64,
    ) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let settings: Vec<(String, Option<String>)> = {
            let mut stmt = tx.prepare(
                "SELECT name, value FROM settings WHERE plugin_key = ?1 AND value IS NOT NULL",
            )?;
            let rows = stmt.query_map(params![from_key], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for (name, value) in settings {
            if let Some(value) = value {
                tx.execute(
                    "UPDATE settings SET value = ?3, updated_at = ?4 WHERE plugin_key = ?1 AND name = ?2",
                    params![to_key, name, value, now],
                )?;
            }
        }
        let models: Vec<(String, String, String, f64)> = {
            let mut stmt = tx.prepare(
                "SELECT surface, declared_name, price, sort_price FROM models WHERE plugin_key = ?1 AND price_source = 'operator'",
            )?;
            let rows = stmt.query_map(params![from_key], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, f64>(3)?,
                ))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for (surface, declared_name, price, sort_price) in models {
            tx.execute(
                "UPDATE models SET price = ?4, price_source = 'operator', sort_price = ?5 WHERE plugin_key = ?1 AND surface = ?2 AND declared_name = ?3",
                params![to_key, surface, declared_name, price, sort_price],
            )?;
        }
        let entries: Vec<(String, String, String, f64)> = {
            let mut stmt = tx.prepare(
                "SELECT kind, local_name, price, sort_price FROM entries WHERE plugin_key = ?1 AND price_source = 'operator'",
            )?;
            let rows = stmt.query_map(params![from_key], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, f64>(3)?,
                ))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        for (kind, local_name, price, sort_price) in entries {
            tx.execute(
                "UPDATE entries SET price = ?4, price_source = 'operator', sort_price = ?5 WHERE plugin_key = ?1 AND kind = ?2 AND local_name = ?3",
                params![to_key, kind, local_name, price, sort_price],
            )?;
        }
        // Cross-key `replace` moves host-managed OAuth state: remembered descriptor block,
        // grants (so a connected account survives the migration) and pending flows.
        let oauth_config: Option<String> = tx
            .query_row(
                "SELECT oauth_json FROM oauth_configs WHERE plugin_key = ?1",
                params![from_key],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(oauth_json) = oauth_config {
            tx.execute(
                "INSERT INTO oauth_configs (plugin_key, oauth_json, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(plugin_key) DO UPDATE SET oauth_json = excluded.oauth_json, updated_at = excluded.updated_at",
                params![to_key, oauth_json, now],
            )?;
            tx.execute(
                "DELETE FROM oauth_configs WHERE plugin_key = ?1",
                params![from_key],
            )?;
        }
        tx.execute(
            "UPDATE OR REPLACE oauth_grants SET plugin_key = ?2, updated_at = ?3 WHERE plugin_key = ?1",
            params![from_key, to_key, now],
        )?;
        tx.execute(
            "UPDATE oauth_flows SET plugin_key = ?2 WHERE plugin_key = ?1",
            params![from_key, to_key],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Sets the `plugins.registry_id` provenance column for an installed plugin key.
    pub fn set_plugin_registry_id(
        &self,
        plugin_key: &str,
        registry_id: Option<&str>,
    ) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "UPDATE plugins SET registry_id = ?2 WHERE plugin_key = ?1",
            params![plugin_key, registry_id],
        )?;
        Ok(())
    }

    /// Reads `plugins.registry_id` for an installed plugin key.
    pub fn plugin_registry_id(&self, plugin_key: &str) -> Result<Option<String>> {
        let conn = self.lock();
        Ok(conn
            .query_row(
                "SELECT registry_id FROM plugins WHERE plugin_key = ?1",
                params![plugin_key],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten())
    }
}
