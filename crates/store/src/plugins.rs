//! Plugin rows: install/update record writes and lookups (data-shapes §1, D80, D105).

use std::collections::HashMap;

use atomic_router_shared::price::Price;
use atomic_router_shared::surface::{EntryKind, Surface};
use rusqlite::OptionalExtension;
use rusqlite::params;

use crate::aliases::recompute_model_names_conn;
use crate::catalog::{plugin_fts_names, refresh_plugin_fts_tx, remove_plugin_fts_tx};
use crate::rows::{EntryRow, ModelRow, PluginRow, SettingDesc, SkillRow};
use crate::{Db, Result};

const SELECT_PLUGIN: &str = "SELECT id, plugin_key, slug, source, source_ref, version, sha256, status, status_error, contract, hosts, installed_at, updated_at, described_at, dependencies, catalog_ttl_s, synced_at, sync_error, descriptor_hash, descriptor_json FROM plugins";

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
        upsert_plugin_conn(&conn, plugin)
    }

    /// Records a successful `sync()`: `synced_at = synced_at_ms`, clears `sync_error`.
    pub fn set_plugin_synced(&self, plugin_key: &str, synced_at_ms: i64) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "UPDATE plugins SET synced_at = ?2, sync_error = NULL WHERE plugin_key = ?1",
            params![plugin_key, synced_at_ms],
        )?;
        Ok(())
    }

    /// Records a failed `sync()`: sets `sync_error`, leaves `synced_at` and status unchanged.
    pub fn set_plugin_sync_error(&self, plugin_key: &str, message: &str) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "UPDATE plugins SET sync_error = ?2 WHERE plugin_key = ?1",
            params![plugin_key, message],
        )?;
        Ok(())
    }

    /// Marks a dynamic plugin due for sync (`synced_at = 0`) after a setting change.
    pub fn reset_plugin_synced(&self, plugin_key: &str) -> Result<()> {
        let conn = self.lock();
        conn.execute(
            "UPDATE plugins SET synced_at = 0 WHERE plugin_key = ?1",
            params![plugin_key],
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

    /// Active dynamic plugins whose catalog is due for a `sync()` at `now_ms`, oldest
    /// `synced_at` first, at most `limit` rows: the `plugins_due_sync` index query (D268).
    pub fn plugins_due_sync(&self, now_ms: i64, limit: usize) -> Result<Vec<PluginRow>> {
        let conn = self.lock();
        let sql = format!(
            "{SELECT_PLUGIN} WHERE status = 'active' AND catalog_ttl_s > 0 AND synced_at + catalog_ttl_s * 1000 <= ?1 ORDER BY synced_at ASC LIMIT ?2"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![now_ms, limit as i64], PluginRow::from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Active plugins whose `described_at` is older than `cutoff_ms`, oldest first
    /// (`lazy_refresh` query without a full plugin scan; D268).
    pub fn plugins_due_describe(&self, cutoff_ms: i64) -> Result<Vec<PluginRow>> {
        let conn = self.lock();
        let sql = format!(
            "{SELECT_PLUGIN} WHERE status = 'active' AND described_at <= ?1 ORDER BY described_at ASC"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![cutoff_ms], PluginRow::from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Deletes the plugin row; `settings`, `models`, `entries` and `skills` cascade on
    /// `plugin_key` and the FTS index is resynced in the same transaction.
    pub fn delete_plugin(&self, plugin_key: &str) -> Result<bool> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let old_names = plugin_fts_names(&tx, plugin_key)?;
        let removed = tx.execute(
            "DELETE FROM plugins WHERE plugin_key = ?1",
            params![plugin_key],
        )? > 0;
        if removed {
            remove_plugin_fts_tx(&tx, &old_names)?;
        }
        tx.commit()?;
        if removed {
            self.bump_catalog_generation();
        }
        Ok(removed)
    }
}

fn insert_plugin_conn(conn: &rusqlite::Connection, plugin: &PluginRow) -> Result<()> {
    let hosts = serde_json::to_string(&plugin.hosts)?;
    let dependencies = serde_json::to_string(&plugin.dependencies)?;
    conn.execute(
        "INSERT INTO plugins (id, plugin_key, slug, source, source_ref, version, sha256, status, status_error, contract, hosts, installed_at, updated_at, described_at, dependencies, catalog_ttl_s, synced_at, sync_error, descriptor_hash, descriptor_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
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
            dependencies,
            plugin.catalog_ttl_s,
            plugin.synced_at,
            plugin.sync_error.as_deref(),
            &plugin.descriptor_hash,
            plugin.descriptor_json.as_deref(),
        ],
    )?;
    Ok(())
}

/// One setting row of a plugin snapshot: descriptor + operator value + `updated_at`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingState {
    pub descriptor: SettingDesc,
    pub value: Option<String>,
    pub updated_at: i64,
}

/// Exact persisted state of one plugin (record + children), used to restore a previous
/// install when an update's `install()` hook fails (D99).
#[derive(Debug, Clone, PartialEq)]
pub struct PluginState {
    pub plugin: PluginRow,
    pub models: Vec<ModelRow>,
    pub entries: Vec<EntryRow>,
    pub skills: Vec<SkillRow>,
    pub settings: Vec<SettingState>,
}

impl Db {
    /// Reads the exact persisted state of `plugin_key`: record, models, entries, skills and
    /// settings (descriptors, operator values, `updated_at`).
    pub fn snapshot_plugin(&self, plugin_key: &str) -> Result<Option<PluginState>> {
        let conn = self.lock();
        let Some(plugin) = conn
            .query_row(
                &format!(
                    "SELECT {} FROM plugins WHERE plugin_key = ?1",
                    PluginRow::COLUMNS
                ),
                params![plugin_key],
                PluginRow::from_row,
            )
            .optional()?
        else {
            return Ok(None);
        };
        let models = {
            let mut stmt = conn.prepare(&format!(
                "SELECT {} FROM models WHERE plugin_key = ?1",
                ModelRow::COLUMNS
            ))?;
            let rows = stmt.query_map(params![plugin_key], ModelRow::from_row)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let entries = {
            let mut stmt = conn.prepare(&format!(
                "SELECT {} FROM entries WHERE plugin_key = ?1",
                EntryRow::COLUMNS
            ))?;
            let rows = stmt.query_map(params![plugin_key], EntryRow::from_row)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let skills = {
            let mut stmt = conn.prepare(&format!(
                "SELECT {} FROM skills WHERE plugin_key = ?1",
                SkillRow::COLUMNS
            ))?;
            let rows = stmt.query_map(params![plugin_key], SkillRow::from_row)?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let settings = {
            let mut stmt = conn.prepare(
                "SELECT name, kind, required, default_value, description, value, updated_at FROM settings WHERE plugin_key = ?1 ORDER BY name ASC",
            )?;
            let rows = stmt.query_map(params![plugin_key], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, i64>(6)?,
                ))
            })?;
            let mut out = Vec::new();
            for row in rows {
                let (name, kind, required, default, description, value, updated_at) = row?;
                out.push(SettingState {
                    descriptor: SettingDesc {
                        name,
                        kind: kind.parse().map_err(crate::StoreError::Data)?,
                        required: required != 0,
                        default,
                        description,
                    },
                    value,
                    updated_at,
                });
            }
            out
        };
        Ok(Some(PluginState {
            plugin,
            models,
            entries,
            skills,
            settings,
        }))
    }

    /// Restores a snapshot exactly: record, models, entries, skills, settings (descriptors
    /// and values) and the FTS index, all in one transaction (D99, D104).
    pub fn restore_plugin(&self, state: &PluginState) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        upsert_plugin_conn(&tx, &state.plugin)?;
        let key = &state.plugin.plugin_key;
        let old_names = plugin_fts_names(&tx, key)?;
        tx.execute("DELETE FROM models WHERE plugin_key = ?1", params![key])?;
        tx.execute("DELETE FROM entries WHERE plugin_key = ?1", params![key])?;
        tx.execute("DELETE FROM skills WHERE plugin_key = ?1", params![key])?;
        tx.execute("DELETE FROM settings WHERE plugin_key = ?1", params![key])?;
        for model in &state.models {
            insert_model_exact(&tx, model, None)?;
        }
        for entry in &state.entries {
            insert_entry_exact(&tx, entry, None)?;
        }
        for skill in &state.skills {
            insert_skill(&tx, skill)?;
        }
        for setting in &state.settings {
            tx.execute(
                "INSERT INTO settings (plugin_key, name, kind, required, default_value, description, value, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    key,
                    &setting.descriptor.name,
                    setting.descriptor.kind.as_str(),
                    i64::from(setting.descriptor.required),
                    setting.descriptor.default.as_deref(),
                    setting.descriptor.description.as_deref(),
                    setting.value.as_deref(),
                    setting.updated_at,
                ],
            )?;
        }
        refresh_plugin_fts_tx(&tx, key, &old_names)?;
        recompute_model_names_conn(&tx)?;
        tx.commit()?;
        self.bump_catalog_generation();
        Ok(())
    }

    /// One transaction for a successful pre-hook install write: plugin record, setting
    /// descriptors (values preserved), the install request's setting values, catalog rows
    /// (operator prices preserved) and the FTS index (D77, D107).
    #[allow(clippy::too_many_arguments)]
    pub fn apply_plugin_install(
        &self,
        plugin: &PluginRow,
        descriptors: &[SettingDesc],
        values: &std::collections::BTreeMap<String, String>,
        models: &[ModelRow],
        entries: &[EntryRow],
        skills: &[SkillRow],
        now_ms: i64,
    ) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let plugin_key = &plugin.plugin_key;
        upsert_plugin_conn(&tx, plugin)?;
        replace_descriptors_tx(&tx, plugin_key, descriptors)?;
        for (name, value) in values {
            tx.execute(
                "UPDATE settings SET value = ?3, updated_at = ?4 WHERE plugin_key = ?1 AND name = ?2",
                params![plugin_key, name, value, now_ms],
            )?;
        }
        replace_models_preserving_operator(&tx, plugin_key, models, &HashMap::new())?;
        replace_entries_preserving_operator(&tx, plugin_key, entries, &HashMap::new())?;
        tx.execute(
            "DELETE FROM skills WHERE plugin_key = ?1",
            params![plugin_key],
        )?;
        for skill in skills {
            insert_skill(&tx, skill)?;
        }
        recompute_model_names_conn(&tx)?;
        tx.commit()?;
        self.bump_catalog_generation();
        Ok(())
    }

    /// One transaction for an admin/boot refresh: plugin record, setting descriptors
    /// (values preserved), catalog rows (operator prices preserved, per-model/per-entry
    /// `timeout_ms` written in the same INSERT — D248, D298) and the FTS index. The WAL is
    /// truncated best-effort after the commit (D298).
    #[allow(clippy::too_many_arguments)]
    pub fn apply_plugin_refresh(
        &self,
        plugin: &PluginRow,
        descriptors: &[SettingDesc],
        models: &[ModelRow],
        entries: &[EntryRow],
        skills: &[SkillRow],
        model_timeouts: &[(Surface, String, Option<i64>)],
        entry_timeouts: &[(EntryKind, String, Option<i64>)],
    ) -> Result<()> {
        let model_timeouts: HashMap<(Surface, String), Option<i64>> = model_timeouts
            .iter()
            .map(|(surface, declared_name, timeout_ms)| {
                ((*surface, declared_name.clone()), *timeout_ms)
            })
            .collect();
        let entry_timeouts: HashMap<(EntryKind, String), Option<i64>> = entry_timeouts
            .iter()
            .map(|(kind, local_name, timeout_ms)| ((*kind, local_name.clone()), *timeout_ms))
            .collect();
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let plugin_key = &plugin.plugin_key;
        upsert_plugin_conn(&tx, plugin)?;
        replace_descriptors_tx(&tx, plugin_key, descriptors)?;
        replace_models_preserving_operator(&tx, plugin_key, models, &model_timeouts)?;
        replace_entries_preserving_operator(&tx, plugin_key, entries, &entry_timeouts)?;
        tx.execute(
            "DELETE FROM skills WHERE plugin_key = ?1",
            params![plugin_key],
        )?;
        for skill in skills {
            insert_skill(&tx, skill)?;
        }
        recompute_model_names_conn(&tx)?;
        tx.commit()?;
        drop(conn);
        self.bump_catalog_generation();
        self.truncate_wal();
        Ok(())
    }

    /// Writes an `incompatible` plugin record and clears any previous catalog rows,
    /// setting descriptors and FTS entries for its key in one transaction (D105).
    pub fn apply_plugin_incompatible(&self, plugin: &PluginRow) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        upsert_plugin_conn(&tx, plugin)?;
        let key = &plugin.plugin_key;
        let old_names = plugin_fts_names(&tx, key)?;
        tx.execute("DELETE FROM settings WHERE plugin_key = ?1", params![key])?;
        tx.execute("DELETE FROM models WHERE plugin_key = ?1", params![key])?;
        tx.execute("DELETE FROM entries WHERE plugin_key = ?1", params![key])?;
        tx.execute("DELETE FROM skills WHERE plugin_key = ?1", params![key])?;
        remove_plugin_fts_tx(&tx, &old_names)?;
        tx.commit()?;
        self.bump_catalog_generation();
        Ok(())
    }
}

fn upsert_plugin_conn(conn: &rusqlite::Connection, plugin: &PluginRow) -> Result<()> {
    let hosts = serde_json::to_string(&plugin.hosts)?;
    let dependencies = serde_json::to_string(&plugin.dependencies)?;
    conn.execute(
        "INSERT INTO plugins (id, plugin_key, slug, source, source_ref, version, sha256, status, status_error, contract, hosts, installed_at, updated_at, described_at, dependencies, catalog_ttl_s, synced_at, sync_error, descriptor_hash, descriptor_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)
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
           described_at = excluded.described_at,
           dependencies = excluded.dependencies,
           catalog_ttl_s = excluded.catalog_ttl_s,
           synced_at = excluded.synced_at,
           sync_error = excluded.sync_error,
           descriptor_hash = excluded.descriptor_hash,
           descriptor_json = excluded.descriptor_json",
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
            dependencies,
            plugin.catalog_ttl_s,
            plugin.synced_at,
            plugin.sync_error.as_deref(),
            &plugin.descriptor_hash,
            plugin.descriptor_json.as_deref(),
        ],
    )?;
    Ok(())
}

fn replace_descriptors_tx(
    conn: &rusqlite::Connection,
    plugin_key: &str,
    descriptors: &[SettingDesc],
) -> Result<()> {
    let existing: Vec<String> = {
        let mut stmt = conn.prepare("SELECT name FROM settings WHERE plugin_key = ?1")?;
        let rows = stmt.query_map(params![plugin_key], |row| row.get(0))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for name in existing {
        if !descriptors.iter().any(|d| d.name == name) {
            conn.execute(
                "DELETE FROM settings WHERE plugin_key = ?1 AND name = ?2",
                params![plugin_key, name],
            )?;
        }
    }
    for descriptor in descriptors {
        conn.execute(
            "INSERT INTO settings (plugin_key, name, kind, required, default_value, description, value, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, 0)
             ON CONFLICT(plugin_key, name) DO UPDATE SET
               kind = excluded.kind,
               required = excluded.required,
               default_value = excluded.default_value,
               description = excluded.description",
            params![
                plugin_key,
                &descriptor.name,
                descriptor.kind.as_str(),
                i64::from(descriptor.required),
                descriptor.default.as_deref(),
                descriptor.description.as_deref(),
            ],
        )?;
    }
    Ok(())
}

fn insert_model_exact(
    conn: &rusqlite::Connection,
    model: &ModelRow,
    timeout_ms: Option<i64>,
) -> Result<()> {
    conn.execute(
        "INSERT INTO models (plugin_key, surface, declared_name, name, capabilities, plugin_price, price, price_source, sort_price, refreshed_at, timeout_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            &model.plugin_key,
            model.surface.as_str(),
            &model.declared_name,
            &model.name,
            serde_json::to_string(&model.capabilities)?,
            serde_json::to_string(&model.plugin_price)?,
            serde_json::to_string(&model.price)?,
            model.price_source.as_str(),
            model.sort_price,
            model.refreshed_at,
            timeout_ms,
        ],
    )?;
    Ok(())
}

fn insert_entry_exact(
    conn: &rusqlite::Connection,
    entry: &EntryRow,
    timeout_ms: Option<i64>,
) -> Result<()> {
    conn.execute(
        "INSERT INTO entries (plugin_key, kind, local_name, mcp_name, description, input_schema, output_schema, tags, plugin_price, price, price_source, sort_price, refreshed_at, timeout_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![
            &entry.plugin_key,
            entry.kind.as_str(),
            &entry.local_name,
            &entry.mcp_name,
            &entry.description,
            serde_json::to_string(&entry.input_schema)?,
            entry
                .output_schema
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?,
            serde_json::to_string(&entry.tags)?,
            serde_json::to_string(&entry.plugin_price)?,
            serde_json::to_string(&entry.price)?,
            entry.price_source.as_str(),
            entry.sort_price,
            entry.refreshed_at,
            timeout_ms,
        ],
    )?;
    Ok(())
}

fn insert_skill(conn: &rusqlite::Connection, skill: &SkillRow) -> Result<()> {
    conn.execute(
        "INSERT INTO skills (plugin_key, name, description, files) VALUES (?1, ?2, ?3, ?4)",
        params![
            &skill.plugin_key,
            &skill.name,
            &skill.description,
            serde_json::to_string(&skill.files)?,
        ],
    )?;
    Ok(())
}

fn replace_models_preserving_operator(
    conn: &rusqlite::Connection,
    plugin_key: &str,
    models: &[ModelRow],
    timeouts: &HashMap<(Surface, String), Option<i64>>,
) -> Result<()> {
    let mut operator: std::collections::HashMap<
        (atomic_router_shared::surface::Surface, String),
        (Price, f64),
    > = std::collections::HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT surface, declared_name, price, sort_price FROM models WHERE plugin_key = ?1 AND price_source = 'operator'",
        )?;
        let rows = stmt.query_map(params![plugin_key], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, f64>(3)?,
            ))
        })?;
        for row in rows {
            let (surface, declared_name, price, sort_price) = row?;
            operator.insert(
                (
                    surface.parse().map_err(crate::StoreError::Data)?,
                    declared_name,
                ),
                (serde_json::from_str(&price)?, sort_price),
            );
        }
    }
    conn.execute(
        "DELETE FROM models WHERE plugin_key = ?1",
        params![plugin_key],
    )?;
    for model in models {
        let key = (model.surface, model.declared_name.clone());
        let (price, price_source, sort_price) = match operator.get(&key) {
            Some((price, sort_price)) => (
                price.clone(),
                atomic_router_shared::surface::PriceSource::Operator,
                *sort_price,
            ),
            None => (
                model.price.clone(),
                atomic_router_shared::surface::PriceSource::Plugin,
                model.sort_price,
            ),
        };
        let mut row = model.clone();
        row.price = price;
        row.price_source = price_source;
        row.sort_price = sort_price;
        insert_model_exact(conn, &row, timeouts.get(&key).copied().flatten())?;
    }
    Ok(())
}

fn replace_entries_preserving_operator(
    conn: &rusqlite::Connection,
    plugin_key: &str,
    entries: &[EntryRow],
    timeouts: &HashMap<(EntryKind, String), Option<i64>>,
) -> Result<()> {
    let mut operator: std::collections::HashMap<
        (atomic_router_shared::surface::EntryKind, String),
        (Price, f64),
    > = std::collections::HashMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT kind, local_name, price, sort_price FROM entries WHERE plugin_key = ?1 AND price_source = 'operator'",
        )?;
        let rows = stmt.query_map(params![plugin_key], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, f64>(3)?,
            ))
        })?;
        for row in rows {
            let (kind, local_name, price, sort_price) = row?;
            operator.insert(
                (kind.parse().map_err(crate::StoreError::Data)?, local_name),
                (serde_json::from_str(&price)?, sort_price),
            );
        }
    }
    let old_names = plugin_fts_names(conn, plugin_key)?;
    conn.execute(
        "DELETE FROM entries WHERE plugin_key = ?1",
        params![plugin_key],
    )?;
    for entry in entries {
        let key = (entry.kind, entry.local_name.clone());
        let (price, price_source, sort_price) = match operator.get(&key) {
            Some((price, sort_price)) => (
                price.clone(),
                atomic_router_shared::surface::PriceSource::Operator,
                *sort_price,
            ),
            None => (
                entry.price.clone(),
                atomic_router_shared::surface::PriceSource::Plugin,
                entry.sort_price,
            ),
        };
        let mut row = entry.clone();
        row.price = price;
        row.price_source = price_source;
        row.sort_price = sort_price;
        insert_entry_exact(conn, &row, timeouts.get(&key).copied().flatten())?;
    }
    refresh_plugin_fts_tx(conn, plugin_key, &old_names)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use atomic_router_shared::surface::{PluginSource, PluginStatus};
    fn temp_db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Db::open(&dir.path().join("router.sqlite3")).expect("open");
        (dir, db)
    }

    #[test]
    fn plugin_sync_fields_round_trip() {
        let (_dir, db) = temp_db();
        let mut plugin = PluginRow {
            id: "local:demo".to_string(),
            plugin_key: "local:demo".to_string(),
            slug: "local_demo".to_string(),
            source: PluginSource::Local,
            source_ref: "/tmp/demo.wasm".to_string(),
            version: None,
            sha256: "ab".to_string(),
            status: PluginStatus::Active,
            status_error: None,
            contract: "atomic-router:provider@0.4.0".to_string(),
            hosts: vec!["127.0.0.1".to_string()],
            installed_at: 1,
            updated_at: 1,
            described_at: 1,
            dependencies: vec![
                "github:org/repo:v1:dep.wasm".to_string(),
                "local:other".to_string(),
            ],
            catalog_ttl_s: 3600,
            synced_at: 0,
            sync_error: None,
            descriptor_hash: String::new(),
            descriptor_json: None,
        };
        db.insert_plugin(&plugin).unwrap();
        let loaded = db.get_plugin("local:demo").unwrap().unwrap();
        assert_eq!(loaded.dependencies, plugin.dependencies);
        assert_eq!(loaded.catalog_ttl_s, 3600);
        assert_eq!(loaded.synced_at, 0);
        assert_eq!(loaded.sync_error, None);

        db.set_plugin_synced("local:demo", 42).unwrap();
        let loaded = db.get_plugin("local:demo").unwrap().unwrap();
        assert_eq!(loaded.synced_at, 42);
        assert_eq!(loaded.sync_error, None);

        db.set_plugin_sync_error("local:demo", "boom").unwrap();
        let loaded = db.get_plugin("local:demo").unwrap().unwrap();
        assert_eq!(loaded.synced_at, 42);
        assert_eq!(loaded.sync_error.as_deref(), Some("boom"));

        db.reset_plugin_synced("local:demo").unwrap();
        let loaded = db.get_plugin("local:demo").unwrap().unwrap();
        assert_eq!(loaded.synced_at, 0);
        assert_eq!(loaded.sync_error.as_deref(), Some("boom"));

        plugin.status = PluginStatus::Error;
        plugin.sync_error = Some("kept".to_string());
        db.upsert_plugin(&plugin).unwrap();
        let loaded = db.get_plugin("local:demo").unwrap().unwrap();
        assert_eq!(loaded.status, PluginStatus::Error);
        assert_eq!(loaded.sync_error.as_deref(), Some("kept"));
        assert_eq!(loaded.dependencies.len(), 2);
    }

    #[test]
    fn apply_plugin_refresh_writes_timeouts_in_the_refresh_transaction() {
        let (_dir, db) = temp_db();
        let plugin = PluginRow {
            id: "local:timeouts".to_string(),
            plugin_key: "local:timeouts".to_string(),
            slug: "local_timeouts".to_string(),
            source: PluginSource::Local,
            source_ref: "/tmp/timeouts.wasm".to_string(),
            version: None,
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
        };
        let price = atomic_router_shared::price::Price {
            currency: "USD".to_string(),
            rules: vec![],
        };
        let model = ModelRow {
            plugin_key: "local:timeouts".to_string(),
            surface: Surface::Chat,
            declared_name: "chat-model".to_string(),
            name: "chat-model".to_string(),
            capabilities: vec![],
            plugin_price: price.clone(),
            price: price.clone(),
            price_source: atomic_router_shared::surface::PriceSource::Plugin,
            sort_price: 0.0,
            refreshed_at: 1,
        };
        let entry = EntryRow {
            plugin_key: "local:timeouts".to_string(),
            kind: EntryKind::Tool,
            local_name: "echo".to_string(),
            mcp_name: atomic_router_shared::naming::mcp_name("local:timeouts", "echo"),
            description: "echo".to_string(),
            input_schema: serde_json::json!({"type": "object"}),
            output_schema: None,
            tags: vec![],
            plugin_price: price.clone(),
            price,
            price_source: atomic_router_shared::surface::PriceSource::Plugin,
            sort_price: 0.0,
            refreshed_at: 1,
        };
        db.apply_plugin_refresh(
            &plugin,
            &[],
            &[model],
            &[entry],
            &[],
            &[(Surface::Chat, "chat-model".to_string(), Some(12_345))],
            &[(EntryKind::Tool, "echo".to_string(), Some(67_890))],
        )
        .unwrap();
        assert_eq!(
            db.chain_targets(Surface::Chat, "chat-model").unwrap()[0].timeout_ms,
            Some(12_345)
        );
        assert_eq!(
            db.entry_timeout_ms("local:timeouts", EntryKind::Tool, "echo")
                .unwrap(),
            Some(67_890)
        );
        // Per-row update helpers remain available for operator paths (D248).
        assert!(
            db.set_model_timeout_ms("local:timeouts", Surface::Chat, "chat-model", Some(1))
                .unwrap()
        );
        assert_eq!(
            db.chain_targets(Surface::Chat, "chat-model").unwrap()[0].timeout_ms,
            Some(1)
        );
    }
}
