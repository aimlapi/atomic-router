//! Plugin rows: install/update record writes and lookups (data-shapes §1, D80, D105).

use rusqlite::OptionalExtension;
use rusqlite::params;

use crate::catalog::rebuild_fts_tx;
use crate::rows::PluginRow;
use crate::{Db, Result};

const SELECT_PLUGIN: &str = "SELECT id, plugin_key, slug, source, source_ref, version, sha256, status, status_error, contract, hosts, installed_at, updated_at, described_at FROM plugins";

impl Db {
    /// Inserts a fresh plugin record (errors on a duplicate key, slug or id).
    pub fn insert_plugin(&self, plugin: &PluginRow) -> Result<()> {
        let conn = self.lock();
        insert_plugin_conn(&conn, plugin)
    }

    /// Inserts or updates the plugin record for `plugin_key` without deleting the row (so
    /// `ON DELETE CASCADE` children survive an update, D80).
    pub fn upsert_plugin(&self, plugin: &PluginRow) -> Result<()> {
        let conn = self.lock();
        let hosts = serde_json::to_string(&plugin.hosts)?;
        conn.execute(
            "INSERT INTO plugins (id, plugin_key, slug, source, source_ref, version, sha256, status, status_error, contract, hosts, installed_at, updated_at, described_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
             ON CONFLICT(plugin_key) DO UPDATE SET
               id = excluded.id,
               slug = excluded.slug,
               source = excluded.source,
               source_ref = excluded.source_ref,
               version = excluded.version,
               sha256 = excluded.sha256,
               status = excluded.status,
               status_error = excluded.status_error,
               contract = excluded.contract,
               hosts = excluded.hosts,
               installed_at = excluded.installed_at,
               updated_at = excluded.updated_at,
               described_at = excluded.described_at",
            params![
                &plugin.id,
                &plugin.plugin_key,
                &plugin.slug,
                plugin.source.as_str(),
                &plugin.source_ref,
                plugin.version.as_deref(),
                &plugin.sha256,
                plugin.status.as_str(),
                plugin.status_error.as_deref(),
                &plugin.contract,
                hosts,
                plugin.installed_at,
                plugin.updated_at,
                plugin.described_at,
            ],
        )?;
        Ok(())
    }

    /// Resolves `{plugin_id}`: `plugins.id` first, then `plugins.plugin_key` (D105).
    pub fn get_plugin(&self, id_or_key: &str) -> Result<Option<PluginRow>> {
        let conn = self.lock();
        let sql = format!(
            "{SELECT_PLUGIN} WHERE id = ?1 OR plugin_key = ?1 ORDER BY CASE WHEN id = ?1 THEN 0 ELSE 1 END LIMIT 1"
        );
        Ok(conn
            .query_row(&sql, params![id_or_key], PluginRow::from_row)
            .optional()?)
    }

    /// Every plugin, ordered by `plugin_key` ascending (D109).
    pub fn list_plugins(&self) -> Result<Vec<PluginRow>> {
        let conn = self.lock();
        let sql = format!("{SELECT_PLUGIN} ORDER BY plugin_key ASC");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], PluginRow::from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Deletes the plugin row; `settings`, `models`, `entries` and `skills` cascade on
    /// `plugin_key` and the FTS index is resynced in the same transaction.
    pub fn delete_plugin(&self, plugin_key: &str) -> Result<bool> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let removed = tx.execute(
            "DELETE FROM plugins WHERE plugin_key = ?1",
            params![plugin_key],
        )? > 0;
        if removed {
            rebuild_fts_tx(&tx)?;
        }
        tx.commit()?;
        Ok(removed)
    }
}

fn insert_plugin_conn(conn: &rusqlite::Connection, plugin: &PluginRow) -> Result<()> {
    let hosts = serde_json::to_string(&plugin.hosts)?;
    conn.execute(
        "INSERT INTO plugins (id, plugin_key, slug, source, source_ref, version, sha256, status, status_error, contract, hosts, installed_at, updated_at, described_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            &plugin.id,
            &plugin.plugin_key,
            &plugin.slug,
            plugin.source.as_str(),
            &plugin.source_ref,
            plugin.version.as_deref(),
            &plugin.sha256,
            plugin.status.as_str(),
            plugin.status_error.as_deref(),
            &plugin.contract,
            hosts,
            plugin.installed_at,
            plugin.updated_at,
            plugin.described_at,
        ],
    )?;
    Ok(())
}
