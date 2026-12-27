//! Setting descriptors, operator values, and the `SettingsSource` implementation (D73, D102).

use std::collections::HashSet;

use atomic_router_shared::settings::{SettingsSnapshot, SettingsSource};
use rusqlite::OptionalExtension;
use rusqlite::params;

use crate::rows::{SettingDesc, SettingRow};
use crate::{Db, Result};

impl Db {
    /// Writes the plugin's setting descriptors: updates present ones (keeping their operator
    /// values), inserts new ones, drops descriptors no longer declared (D77 refresh).
    pub fn replace_setting_descriptors(
        &self,
        plugin_key: &str,
        descriptors: &[SettingDesc],
    ) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let existing: Vec<String> = {
            let mut stmt = tx.prepare("SELECT name FROM settings WHERE plugin_key = ?1")?;
            let rows = stmt.query_map(params![plugin_key], |row| row.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let new_names: HashSet<&str> = descriptors.iter().map(|d| d.name.as_str()).collect();
        for name in existing {
            if !new_names.contains(name.as_str()) {
                tx.execute(
                    "DELETE FROM settings WHERE plugin_key = ?1 AND name = ?2",
                    params![plugin_key, name],
                )?;
            }
        }
        for descriptor in descriptors {
            tx.execute(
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
        tx.commit()?;
        Ok(())
    }

    /// The plugin's setting descriptors, ordered by `name`.
    pub fn list_setting_descriptors(&self, plugin_key: &str) -> Result<Vec<SettingDesc>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT name, kind, required, default_value, description FROM settings WHERE plugin_key = ?1 ORDER BY name ASC",
        )?;
        let rows = stmt.query_map(params![plugin_key], |row| {
            let kind: String = row.get(1)?;
            Ok((
                row.get::<_, String>(0)?,
                kind,
                row.get::<_, i64>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        })?;
        let mut descriptors = Vec::new();
        for row in rows {
            let (name, kind, required, default, description) = row?;
            let kind = kind.parse().map_err(crate::StoreError::Data)?;
            descriptors.push(SettingDesc {
                name,
                kind,
                required: required != 0,
                default,
                description,
            });
        }
        Ok(descriptors)
    }

    /// Settings (with their plugin's installed id), optionally filtered by `plugins.id` or
    /// `plugins.plugin_key` (D105); ordered by `plugin_key`, then `name` (D109).
    pub fn list_settings(&self, id_or_key: Option<&str>) -> Result<Vec<SettingRow>> {
        let conn = self.lock();
        let mut sql = format!(
            "SELECT {} FROM settings s JOIN plugins p ON p.plugin_key = s.plugin_key",
            SettingRow::COLUMNS
        );
        let mut args: Vec<String> = Vec::new();
        if let Some(filter) = id_or_key {
            sql.push_str(" WHERE p.id = ?1 OR s.plugin_key = ?1");
            args.push(filter.to_string());
        }
        sql.push_str(" ORDER BY s.plugin_key ASC, s.name ASC");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(
            rusqlite::params_from_iter(args.iter()),
            SettingRow::from_row,
        )?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// One setting row by `plugins.id` or `plugins.plugin_key` and setting name.
    /// Required setting names of one plugin with neither an operator value nor a default,
    /// ordered by name (`WHERE plugin_key = ?1`; per-plugin instead of a full scan, D268).
    pub fn missing_required_settings(&self, plugin_key: &str) -> Result<Vec<String>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT name FROM settings WHERE plugin_key = ?1 AND required = 1 AND value IS NULL AND default_value IS NULL ORDER BY name ASC",
        )?;
        let rows = stmt.query_map(params![plugin_key], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<String>>>()?)
    }

    pub fn get_setting(&self, id_or_key: &str, name: &str) -> Result<Option<SettingRow>> {
        let conn = self.lock();
        let sql = format!(
            "SELECT {} FROM settings s JOIN plugins p ON p.plugin_key = s.plugin_key WHERE (p.id = ?1 OR s.plugin_key = ?1) AND s.name = ?2 LIMIT 1",
            SettingRow::COLUMNS
        );
        Ok(conn
            .query_row(&sql, params![id_or_key, name], SettingRow::from_row)
            .optional()?)
    }

    /// Sets (`Some`) or clears (`None`, D102) the operator value of a declared setting.
    /// Returns false when the setting is undeclared.
    pub fn set_setting_value(
        &self,
        plugin_key: &str,
        name: &str,
        value: Option<&str>,
        now_ms: i64,
    ) -> Result<bool> {
        let conn = self.lock();
        let updated = conn.execute(
            "UPDATE settings SET value = ?3, updated_at = ?4 WHERE plugin_key = ?1 AND name = ?2",
            params![plugin_key, name, value, now_ms],
        )?;
        Ok(updated > 0)
    }
}

impl SettingsSource for Db {
    /// Name → value text: operator value else default; unset omitted (D102).
    fn snapshot(&self, plugin_key: &str) -> SettingsSnapshot {
        let conn = self.lock();
        let result = (|| -> rusqlite::Result<Vec<(String, Option<String>)>> {
            let mut stmt = conn.prepare(
                "SELECT name, CASE WHEN kind = 'oauth' THEN NULL ELSE COALESCE(value, default_value) END FROM settings WHERE plugin_key = ?1",
            )?;
            let rows = stmt.query_map(params![plugin_key], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })?;
            rows.collect()
        })();
        let mut snapshot = SettingsSnapshot::new();
        match result {
            Ok(rows) => {
                for (name, value) in rows {
                    if let Some(value) = value {
                        snapshot.insert(name, value);
                    }
                }
            }
            Err(error) => {
                tracing::warn!(plugin_key, error = %error, "settings snapshot failed");
            }
        }
        snapshot
    }
}
