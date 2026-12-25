//! Catalog rows (models, entries, skills), the FTS5 index and price writes
//! (data-shapes §1/§3, D62, D86, D91, D104, D109).

use std::collections::HashMap;

use atomic_router_shared::price::Price;
use atomic_router_shared::surface::{EntryKind, PriceSource, Surface};
use rusqlite::{Connection, OptionalExtension, params};

use crate::rows::{EntryRow, ModelRow, SearchRow, SkillRow, TargetRow};
use crate::{Db, Result, StoreError};

impl Db {
    /// Replaces a plugin's whole catalog in one transaction: models, entries, skills and
    /// the FTS index.
    pub fn replace_plugin_catalog(
        &self,
        plugin_key: &str,
        models: &[ModelRow],
        entries: &[EntryRow],
        skills: &[SkillRow],
    ) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        replace_models_tx(&tx, plugin_key, models)?;
        replace_entries_tx(&tx, plugin_key, entries)?;
        replace_skills_tx(&tx, plugin_key, skills)?;
        rebuild_fts_tx(&tx)?;
        tx.commit()?;
        Ok(())
    }

    /// Replaces a plugin's models: refresh always writes `plugin_price` and `refreshed_at`,
    /// overwrites `price`/`sort_price` only where `price_source = 'plugin'`, preserves
    /// operator price edits and drops rows no longer declared (D62, D109).
    pub fn replace_models(&self, plugin_key: &str, models: &[ModelRow]) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        replace_models_tx(&tx, plugin_key, models)?;
        tx.commit()?;
        Ok(())
    }

    /// Replaces a plugin's entries and resyncs the FTS index in the same transaction
    /// (D104).
    pub fn replace_entries(&self, plugin_key: &str, entries: &[EntryRow]) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        replace_entries_tx(&tx, plugin_key, entries)?;
        rebuild_fts_tx(&tx)?;
        tx.commit()?;
        Ok(())
    }

    /// Replaces a plugin's skills.
    pub fn replace_skills(&self, plugin_key: &str, skills: &[SkillRow]) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        replace_skills_tx(&tx, plugin_key, skills)?;
        tx.commit()?;
        Ok(())
    }

    /// Rebuilds the FTS index from `entries` in one transaction (DELETE + repopulate; D104).
    pub fn rebuild_entries_fts(&self) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        rebuild_fts_tx(&tx)?;
        tx.commit()?;
        Ok(())
    }

    /// Sets the operator price of a model row: `price`, `price_source = 'operator'` and
    /// `sort_price`; `plugin_price` and `refreshed_at` stay untouched (D109).
    pub fn set_model_price(
        &self,
        plugin_key: &str,
        surface: Surface,
        declared_name: &str,
        price: &Price,
        sort_price: f64,
    ) -> Result<bool> {
        let conn = self.lock();
        let price_json = serde_json::to_string(price)?;
        let updated = conn.execute(
            "UPDATE models SET price = ?4, price_source = 'operator', sort_price = ?5
             WHERE plugin_key = ?1 AND surface = ?2 AND declared_name = ?3",
            params![
                plugin_key,
                surface.as_str(),
                declared_name,
                price_json,
                sort_price
            ],
        )?;
        Ok(updated > 0)
    }

    /// Resets a model row to its plugin price: copies `plugin_price` back, sets
    /// `price_source = 'plugin'` and the recomputed `sort_price` (D62, D109).
    pub fn reset_model_price(
        &self,
        plugin_key: &str,
        surface: Surface,
        declared_name: &str,
        sort_price: f64,
    ) -> Result<bool> {
        let conn = self.lock();
        let updated = conn.execute(
            "UPDATE models SET price = plugin_price, price_source = 'plugin', sort_price = ?4
             WHERE plugin_key = ?1 AND surface = ?2 AND declared_name = ?3",
            params![plugin_key, surface.as_str(), declared_name, sort_price],
        )?;
        Ok(updated > 0)
    }

    /// Sets the operator price of an entry row (see [`Db::set_model_price`]).
    pub fn set_entry_price(
        &self,
        plugin_key: &str,
        kind: EntryKind,
        local_name: &str,
        price: &Price,
        sort_price: f64,
    ) -> Result<bool> {
        let conn = self.lock();
        let price_json = serde_json::to_string(price)?;
        let updated = conn.execute(
            "UPDATE entries SET price = ?4, price_source = 'operator', sort_price = ?5
             WHERE plugin_key = ?1 AND kind = ?2 AND local_name = ?3",
            params![
                plugin_key,
                kind.as_str(),
                local_name,
                price_json,
                sort_price
            ],
        )?;
        Ok(updated > 0)
    }

    /// Resets an entry row to its plugin price (see [`Db::reset_model_price`]).
    pub fn reset_entry_price(
        &self,
        plugin_key: &str,
        kind: EntryKind,
        local_name: &str,
        sort_price: f64,
    ) -> Result<bool> {
        let conn = self.lock();
        let updated = conn.execute(
            "UPDATE entries SET price = plugin_price, price_source = 'plugin', sort_price = ?4
             WHERE plugin_key = ?1 AND kind = ?2 AND local_name = ?3",
            params![plugin_key, kind.as_str(), local_name, sort_price],
        )?;
        Ok(updated > 0)
    }

    pub fn get_model(
        &self,
        plugin_key: &str,
        surface: Surface,
        declared_name: &str,
    ) -> Result<Option<ModelRow>> {
        let conn = self.lock();
        let sql = format!(
            "SELECT {} FROM models WHERE plugin_key = ?1 AND surface = ?2 AND declared_name = ?3",
            ModelRow::COLUMNS
        );
        Ok(conn
            .query_row(
                &sql,
                params![plugin_key, surface.as_str(), declared_name],
                ModelRow::from_row,
            )
            .optional()?)
    }

    pub fn get_entry(
        &self,
        plugin_key: &str,
        kind: EntryKind,
        local_name: &str,
    ) -> Result<Option<EntryRow>> {
        let conn = self.lock();
        let sql = format!(
            "SELECT {} FROM entries WHERE plugin_key = ?1 AND kind = ?2 AND local_name = ?3",
            EntryRow::COLUMNS
        );
        Ok(conn
            .query_row(
                &sql,
                params![plugin_key, kind.as_str(), local_name],
                EntryRow::from_row,
            )
            .optional()?)
    }

    /// Resolves an opaque entry by registered MCP name (D90 addressing).
    /// Every `(mcp_name, plugin_key)` pair currently in `entries`, for the catalog-wide
    /// `mcp_name` uniqueness check in one query (D147).
    pub fn entry_mcp_name_owners(&self) -> Result<Vec<(String, String)>> {
        let conn = self.lock();
        let mut stmt = conn.prepare("SELECT mcp_name, plugin_key FROM entries")?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn get_entry_by_mcp_name(&self, mcp_name: &str) -> Result<Option<EntryRow>> {
        let conn = self.lock();
        let sql = format!(
            "SELECT {} FROM entries WHERE mcp_name = ?1",
            EntryRow::COLUMNS
        );
        Ok(conn
            .query_row(&sql, params![mcp_name], EntryRow::from_row)
            .optional()?)
    }

    /// All models, ordered by `name`, `plugin_key`, `surface`, `declared_name` (D109).
    pub fn list_models(&self) -> Result<Vec<ModelRow>> {
        let conn = self.lock();
        let sql = format!(
            "SELECT {} FROM models ORDER BY name ASC, plugin_key ASC, surface ASC, declared_name ASC",
            ModelRow::COLUMNS
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], ModelRow::from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// All entries, ordered by `sort_price` ascending, ties `mcp_name` ascending (D105).
    pub fn list_entries(&self) -> Result<Vec<EntryRow>> {
        let conn = self.lock();
        let sql = format!(
            "SELECT {} FROM entries ORDER BY sort_price ASC, mcp_name ASC",
            EntryRow::COLUMNS
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], EntryRow::from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// All plugin skills, ordered by `plugin_key`, then `name`.
    pub fn list_skills(&self) -> Result<Vec<SkillRow>> {
        let conn = self.lock();
        let sql = format!(
            "SELECT {} FROM skills ORDER BY plugin_key ASC, name ASC",
            SkillRow::COLUMNS
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], SkillRow::from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Fallback-chain targets for `(surface, canonical name)`: ordered by `sort_price`,
    /// ties `plugin_id`, then `declared_name` (D91).
    pub fn chain_targets(&self, surface: Surface, canonical_name: &str) -> Result<Vec<TargetRow>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT p.id, m.plugin_key, m.surface, m.declared_name, m.sort_price
             FROM models m JOIN plugins p ON p.plugin_key = m.plugin_key
             WHERE m.surface = ?1 AND m.name = ?2
             ORDER BY m.sort_price ASC, p.id ASC, m.declared_name ASC",
        )?;
        let rows = stmt.query_map(params![surface.as_str(), canonical_name], |row| {
            let surface: String = row.get(2)?;
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                surface,
                row.get::<_, String>(3)?,
                row.get::<_, f64>(4)?,
            ))
        })?;
        let mut targets = Vec::new();
        for row in rows {
            let (plugin_id, plugin_key, surface, declared_name, sort_price) = row?;
            targets.push(TargetRow {
                plugin_id,
                plugin_key,
                surface: surface.parse().map_err(StoreError::Data)?,
                declared_name,
                sort_price,
            });
        }
        Ok(targets)
    }

    /// Distinct canonical names of standardized-surface models, sorted ascending
    /// (`/v1/models`, data-shapes §5).
    pub fn canonical_model_names(&self) -> Result<Vec<String>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT DISTINCT name FROM models
             WHERE surface IN ('chat', 'realtime', 'decision', 'audio_tts', 'audio_stt', 'embedding')
             ORDER BY name ASC",
        )?;
        let rows = stmt.query_map([], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<String>>>()?)
    }

    /// `search_tool` over `entries_fts` (D104, D204): the query is split into word tokens,
    /// stopwords/short tokens dropped (falling back to the raw tokens when every token is a
    /// stopword), and each token becomes an FTS5 prefix phrase ORed together
    /// (`"imag"* OR "cat"*`) so a natural query matches rather than requiring every word;
    /// empty query → no results; `limit` clamped to 1..=50. Entries with a known price
    /// (`sort_price` below the unknown sentinel) rank before unknown-price entries, then
    /// `bm25` ascending, then `sort_price` ascending, ties `mcp_name` ascending; `name` =
    /// `mcp_name`.
    pub fn search_entries_fts(&self, query: &str, limit: i64) -> Result<Vec<SearchRow>> {
        let raw_tokens: Vec<String> = query
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .filter(|token| !token.is_empty())
            .map(str::to_ascii_lowercase)
            .collect();
        let filtered: Vec<String> = raw_tokens
            .iter()
            .filter(|token| token.len() >= 2 && !atomic_router_shared::text::is_stopword(token))
            .cloned()
            .collect();
        let tokens = if filtered.is_empty() {
            raw_tokens
        } else {
            filtered
        };
        let mut terms: Vec<String> = Vec::new();
        for token in tokens {
            let term = format!("\"{}\"*", token.replace('"', "\"\""));
            if !terms.contains(&term) {
                terms.push(term);
            }
        }
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let match_expr = terms.join(" OR ");
        let limit = limit.clamp(1, 50);
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT entries_fts.mcp_name, e.description, p.id, bm25(entries_fts), e.price, e.sort_price
             FROM entries_fts
             JOIN entries e ON e.mcp_name = entries_fts.mcp_name
             JOIN plugins p ON p.plugin_key = e.plugin_key
             WHERE entries_fts MATCH ?1
             ORDER BY (e.sort_price >= 1e30) ASC, bm25(entries_fts) ASC, e.sort_price ASC, entries_fts.mcp_name ASC
             LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![match_expr, limit], |row| {
            let price: String = row.get(4)?;
            Ok(SearchRow {
                name: row.get(0)?,
                description: row.get(1)?,
                plugin_id: row.get(2)?,
                score: row.get(3)?,
                price: serde_json::from_str(&price).map_err(|error| {
                    rusqlite::Error::FromSqlConversionFailure(
                        4,
                        rusqlite::types::Type::Text,
                        Box::new(error),
                    )
                })?,
                sort_price: row.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

fn replace_models_tx(conn: &Connection, plugin_key: &str, models: &[ModelRow]) -> Result<()> {
    let mut old_operator: HashMap<(Surface, String), (Price, f64)> = HashMap::new();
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
            let surface: Surface = surface.parse().map_err(StoreError::Data)?;
            let price: Price = serde_json::from_str(&price)?;
            old_operator.insert((surface, declared_name), (price, sort_price));
        }
    }
    conn.execute(
        "DELETE FROM models WHERE plugin_key = ?1",
        params![plugin_key],
    )?;
    for model in models {
        let key = (model.surface, model.declared_name.clone());
        let (price, price_source, sort_price) = match old_operator.get(&key) {
            Some((price, sort_price)) => (price.clone(), PriceSource::Operator, *sort_price),
            None => (model.price.clone(), PriceSource::Plugin, model.sort_price),
        };
        let capabilities = serde_json::to_string(&model.capabilities)?;
        let plugin_price = serde_json::to_string(&model.plugin_price)?;
        let price_json = serde_json::to_string(&price)?;
        conn.execute(
            "INSERT INTO models (plugin_key, surface, declared_name, name, capabilities, plugin_price, price, price_source, sort_price, refreshed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                plugin_key,
                model.surface.as_str(),
                &model.declared_name,
                &model.name,
                capabilities,
                plugin_price,
                price_json,
                price_source.as_str(),
                sort_price,
                model.refreshed_at,
            ],
        )?;
    }
    Ok(())
}

fn replace_entries_tx(conn: &Connection, plugin_key: &str, entries: &[EntryRow]) -> Result<()> {
    let mut old_operator: HashMap<(EntryKind, String), (Price, f64)> = HashMap::new();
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
            let kind: EntryKind = kind.parse().map_err(StoreError::Data)?;
            let price: Price = serde_json::from_str(&price)?;
            old_operator.insert((kind, local_name), (price, sort_price));
        }
    }
    conn.execute(
        "DELETE FROM entries WHERE plugin_key = ?1",
        params![plugin_key],
    )?;
    for entry in entries {
        let key = (entry.kind, entry.local_name.clone());
        let (price, price_source, sort_price) = match old_operator.get(&key) {
            Some((price, sort_price)) => (price.clone(), PriceSource::Operator, *sort_price),
            None => (entry.price.clone(), PriceSource::Plugin, entry.sort_price),
        };
        let input_schema = serde_json::to_string(&entry.input_schema)?;
        let output_schema = entry
            .output_schema
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let tags = serde_json::to_string(&entry.tags)?;
        let plugin_price = serde_json::to_string(&entry.plugin_price)?;
        let price_json = serde_json::to_string(&price)?;
        conn.execute(
            "INSERT INTO entries (plugin_key, kind, local_name, mcp_name, description, input_schema, output_schema, tags, plugin_price, price, price_source, sort_price, refreshed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                plugin_key,
                entry.kind.as_str(),
                &entry.local_name,
                &entry.mcp_name,
                &entry.description,
                input_schema,
                output_schema,
                tags,
                plugin_price,
                price_json,
                price_source.as_str(),
                sort_price,
                entry.refreshed_at,
            ],
        )?;
    }
    Ok(())
}

fn replace_skills_tx(conn: &Connection, plugin_key: &str, skills: &[SkillRow]) -> Result<()> {
    conn.execute(
        "DELETE FROM skills WHERE plugin_key = ?1",
        params![plugin_key],
    )?;
    for skill in skills {
        let files = serde_json::to_string(&skill.files)?;
        conn.execute(
            "INSERT INTO skills (plugin_key, name, description, files) VALUES (?1, ?2, ?3, ?4)",
            params![plugin_key, &skill.name, &skill.description, files],
        )?;
    }
    Ok(())
}

/// Rebuilds `entries_fts` from `entries` (D104). Must run inside the caller's transaction.
pub(crate) fn rebuild_fts_tx(conn: &Connection) -> Result<()> {
    conn.execute("DELETE FROM entries_fts", [])?;
    let rows: Vec<(String, String, String, String, String)> = {
        let mut stmt = conn
            .prepare("SELECT mcp_name, local_name, description, tags, input_schema FROM entries")?;
        let mapped = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?;
        mapped.collect::<rusqlite::Result<_>>()?
    };
    for (mcp_name, local_name, description, tags_json, schema_text) in rows {
        let tags: Vec<String> = serde_json::from_str(&tags_json)?;
        conn.execute(
            "INSERT INTO entries_fts (mcp_name, name, description, tags, schema_text) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![mcp_name, local_name, description, tags.join(" "), schema_text],
        )?;
    }
    Ok(())
}
