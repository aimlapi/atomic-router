//! The single-step alias map and canonical model-name recomputation (D72, D105).

use rusqlite::{OptionalExtension, params};

use crate::rows::AliasRow;
use crate::{Db, Result};

impl Db {
    /// Every alias, ordered by `alias` ascending (D109).
    pub fn list_aliases(&self) -> Result<Vec<AliasRow>> {
        let conn = self.lock();
        let mut stmt =
            conn.prepare("SELECT alias, target, updated_at FROM aliases ORDER BY alias ASC")?;
        let rows = stmt.query_map([], AliasRow::from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn get_alias(&self, alias: &str) -> Result<Option<AliasRow>> {
        let conn = self.lock();
        Ok(conn
            .query_row(
                "SELECT alias, target, updated_at FROM aliases WHERE alias = ?1",
                params![alias],
                AliasRow::from_row,
            )
            .optional()?)
    }

    /// Sets an alias and recomputes `models.name` in the same transaction (D72).
    pub fn set_alias(&self, alias: &str, target: &str, now_ms: i64) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO aliases (alias, target, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(alias) DO UPDATE SET target = excluded.target, updated_at = excluded.updated_at",
            params![alias, target, now_ms],
        )?;
        recompute_model_names_conn(&tx)?;
        tx.commit()?;
        self.bump_catalog_generation();
        Ok(())
    }

    /// Removes an alias and recomputes `models.name` in the same transaction (D72).
    pub fn remove_alias(&self, alias: &str) -> Result<bool> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let removed = tx.execute("DELETE FROM aliases WHERE alias = ?1", params![alias])? > 0;
        if removed {
            recompute_model_names_conn(&tx)?;
        }
        tx.commit()?;
        if removed {
            self.bump_catalog_generation();
        }
        Ok(removed)
    }

    /// Recomputes `models.name` = `alias(declared_name)` if an alias exists, else
    /// `declared_name` (D72).
    pub fn recompute_model_names(&self) -> Result<()> {
        let conn = self.lock();
        recompute_model_names_conn(&conn)
    }
}

pub(crate) fn recompute_model_names_conn(conn: &rusqlite::Connection) -> Result<()> {
    conn.execute(
        "UPDATE models SET name = COALESCE((SELECT target FROM aliases WHERE aliases.alias = models.declared_name), declared_name)",
        [],
    )?;
    Ok(())
}
