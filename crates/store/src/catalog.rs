//! Catalog rows (models, entries, skills), the FTS5 index and price writes
//! (data-shapes §1/§3, D62, D86, D91, D104, D109).

use std::collections::HashMap;

use atomic_router_shared::price::Price;
use atomic_router_shared::surface::{EntryKind, PriceSource, Surface};
use rusqlite::{Connection, OptionalExtension, params};

use crate::aliases::recompute_model_names_conn;
use crate::rows::{EntryRow, ModelRow, SearchRow, SkillRow, TargetRow};

/// Version of the `entries_fts` index/tokenization schema (D298): bump together with any
/// change to the FTS columns/tokenizer so boot rebuilds once; `meta.fts_schema_version`
/// stores the version last written.
pub const FTS_SCHEMA_VERSION: i64 = 1;

fn set_fts_schema_version_tx(conn: &Connection) -> Result<()> {
    conn.execute(
        "INSERT INTO meta (key, value) VALUES ('fts_schema_version', ?1)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![FTS_SCHEMA_VERSION.to_string()],
    )?;
    Ok(())
}
use crate::{Db, Result, StoreError};

/// Lightweight catalog-entry metadata for tool selection without parsing `input_schema`
/// JSON (H-2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryMeta {
    pub mcp_name: String,
    pub local_name: String,
    pub description: String,
    pub tags: Vec<String>,
}

/// Server-side `admin_tools_list` filters (D336): entry kind, owning plugin key and
/// price source. All `None` matches every entry.
#[derive(Debug, Clone, Copy, Default)]
pub struct EntryFilter<'a> {
    pub kind: Option<EntryKind>,
    pub plugin_key: Option<&'a str>,
    pub price_source: Option<PriceSource>,
}

impl EntryFilter<'_> {
    /// `WHERE` fragments on alias `e` with one bind parameter per set filter.
    fn sql(&self) -> (String, Vec<rusqlite::types::Value>) {
        let mut clauses = Vec::new();
        let mut params = Vec::new();
        if let Some(kind) = self.kind {
            clauses.push("e.kind = ?".to_string());
            params.push(rusqlite::types::Value::Text(kind.as_str().to_string()));
        }
        if let Some(plugin_key) = self.plugin_key {
            clauses.push("e.plugin_key = ?".to_string());
            params.push(rusqlite::types::Value::Text(plugin_key.to_string()));
        }
        if let Some(price_source) = self.price_source {
            clauses.push("e.price_source = ?".to_string());
            params.push(rusqlite::types::Value::Text(
                price_source.as_str().to_string(),
            ));
        }
        (clauses.join(" AND "), params)
    }
}

fn entry_row_columns(alias: &str) -> String {
    EntryRow::COLUMNS
        .split(", ")
        .map(|column| format!("{alias}.{column}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// FTS5 OR-of-prefix-phrases match expression for a natural-language query (D104, D204):
/// empty when the query has no usable token. Shared by `search_tool` and the paged
/// `admin_tools_list?q=` path (D336).
fn fts_match_expr(query: &str) -> Option<String> {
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
        let escaped = token.replace('"', "\"\"");
        let term = if token.len() >= 4 {
            format!("\"{escaped}\"*")
        } else {
            format!("\"{escaped}\"")
        };
        if !terms.contains(&term) {
            terms.push(term);
        }
    }
    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" OR "))
    }
}

/// Catalog row counts and per-row `timeout_ms` totals for one plugin (D298).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CatalogTimeoutDigest {
    pub models: i64,
    pub model_timeouts: i64,
    pub model_timeout_sum: i64,
    pub entries: i64,
    pub entry_timeouts: i64,
    pub entry_timeout_sum: i64,
    /// Order-independent hash over every model row's `(surface, declared_name,
    /// timeout_ms)` (D336): detects permuted/swapped per-row timeouts, not just totals.
    pub model_timeout_hash: i64,
    /// Order-independent hash over every entry row's `(kind, local_name, timeout_ms)`.
    pub entry_timeout_hash: i64,
}

/// FNV-1a 64 over one row's `(identity, timeout_ms)` for `CatalogTimeoutDigest` (D336):
/// both the descriptor digest and the stored-catalog digest fold rows with
/// `wrapping_add`, so row order does not matter but a timeout moved between two rows
/// changes the digest.
pub fn timeout_row_hash(identity: &str, timeout_ms: Option<i64>) -> i64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in identity.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash ^= match timeout_ms {
        Some(ms) => ms as u64,
        None => u64::MAX,
    };
    hash = hash.wrapping_mul(0x0100_0000_01b3);
    hash as i64
}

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
        recompute_model_names_conn(&tx)?;
        tx.commit()?;
        self.bump_catalog_generation();
        Ok(())
    }

    /// Replaces a plugin's models: refresh always writes `plugin_price` and `refreshed_at`,
    /// overwrites `price`/`sort_price` only where `price_source = 'plugin'`, preserves
    /// operator price edits and drops rows no longer declared (D62, D109).
    pub fn replace_models(&self, plugin_key: &str, models: &[ModelRow]) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        replace_models_tx(&tx, plugin_key, models)?;
        recompute_model_names_conn(&tx)?;
        tx.commit()?;
        self.bump_catalog_generation();
        Ok(())
    }

    /// Replaces a plugin's entries and resyncs the FTS index in the same transaction
    /// (D104).
    pub fn replace_entries(&self, plugin_key: &str, entries: &[EntryRow]) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        replace_entries_tx(&tx, plugin_key, entries)?;
        tx.commit()?;
        self.bump_catalog_generation();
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
        self.bump_catalog_generation();
        Ok(())
    }

    /// Ensures `entries_fts` is current at boot (D298): rebuilds only when the stored
    /// `meta.fts_schema_version` differs from [`FTS_SCHEMA_VERSION`] or the `entries_fts`
    /// row count differs from `entries`. Returns true when a rebuild ran; an up-to-date
    /// index is skipped without re-tokenizing any schema.
    pub fn ensure_entries_fts(&self) -> Result<bool> {
        let mut conn = self.lock();
        let stored: Option<String> = conn
            .query_row(
                "SELECT value FROM meta WHERE key = 'fts_schema_version'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        let current = stored
            .as_deref()
            .and_then(|value| value.parse::<i64>().ok())
            == Some(FTS_SCHEMA_VERSION);
        let entries_count: i64 =
            conn.query_row("SELECT COUNT(*) FROM entries", [], |row| row.get(0))?;
        let fts_count: i64 =
            conn.query_row("SELECT COUNT(*) FROM entries_fts", [], |row| row.get(0))?;
        if current && entries_count == fts_count {
            return Ok(false);
        }
        let tx = conn.transaction()?;
        rebuild_fts_tx(&tx)?;
        tx.commit()?;
        self.bump_catalog_generation();
        Ok(true)
    }

    /// Total number of catalog entries, across all plugins.
    pub fn count_entries(&self) -> Result<usize> {
        let conn = self.lock();
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM entries", [], |row| row.get(0))?;
        Ok(count as usize)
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
        self.bump_catalog_generation();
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
        self.bump_catalog_generation();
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
        self.bump_catalog_generation();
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
        self.bump_catalog_generation();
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
        let row = conn
            .query_row(&sql, params![mcp_name], EntryRow::from_row)
            .optional()?;
        if row.is_some() {
            self.count_entry_rows_read(1);
        }
        Ok(row)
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

    /// All models of one plugin, ordered by `name`, `surface`, `declared_name` (snapshot
    /// rebuild per plugin; D268).
    pub fn list_models_for_plugin(&self, plugin_key: &str) -> Result<Vec<ModelRow>> {
        let conn = self.lock();
        let sql = format!(
            "SELECT {} FROM models WHERE plugin_key = ?1 ORDER BY name ASC, surface ASC, declared_name ASC",
            ModelRow::COLUMNS
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![plugin_key], ModelRow::from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// All entries of one plugin, ordered by `mcp_name` ascending (D268).
    pub fn list_entries_for_plugin(&self, plugin_key: &str) -> Result<Vec<EntryRow>> {
        let conn = self.lock();
        let sql = format!(
            "SELECT {} FROM entries WHERE plugin_key = ?1 ORDER BY mcp_name ASC",
            EntryRow::COLUMNS
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![plugin_key], EntryRow::from_row)?;
        let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        self.count_entry_rows_read(rows.len());
        Ok(rows)
    }

    /// All skills of one plugin, ordered by `name` ascending (D268).
    pub fn list_skills_for_plugin(&self, plugin_key: &str) -> Result<Vec<SkillRow>> {
        let conn = self.lock();
        let sql = format!(
            "SELECT {} FROM skills WHERE plugin_key = ?1 ORDER BY name ASC",
            SkillRow::COLUMNS
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![plugin_key], SkillRow::from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Per-plugin model row counts (`GROUP BY plugin_key`, one query).
    pub fn model_counts_by_plugin(&self) -> Result<HashMap<String, usize>> {
        let conn = self.lock();
        let mut stmt =
            conn.prepare("SELECT plugin_key, COUNT(*) FROM models GROUP BY plugin_key")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as usize))
        })?;
        Ok(rows.collect::<rusqlite::Result<HashMap<_, _>>>()?)
    }

    /// Per-plugin entry row counts (`GROUP BY plugin_key`, one query).
    pub fn entry_counts_by_plugin(&self) -> Result<HashMap<String, usize>> {
        let conn = self.lock();
        let mut stmt =
            conn.prepare("SELECT plugin_key, COUNT(*) FROM entries GROUP BY plugin_key")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? as usize))
        })?;
        Ok(rows.collect::<rusqlite::Result<HashMap<_, _>>>()?)
    }

    /// One plugin's model row count (`SELECT COUNT(*) ... WHERE plugin_key = ?1`).
    pub fn model_count(&self, plugin_key: &str) -> Result<usize> {
        let conn = self.lock();
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM models WHERE plugin_key = ?1",
            params![plugin_key],
            |row| row.get(0),
        )?;
        Ok(count as usize)
    }

    /// One plugin's entry row count (`SELECT COUNT(*) ... WHERE plugin_key = ?1`).
    pub fn entry_count(&self, plugin_key: &str) -> Result<usize> {
        let conn = self.lock();
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM entries WHERE plugin_key = ?1",
            params![plugin_key],
            |row| row.get(0),
        )?;
        Ok(count as usize)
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
        let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        self.count_entry_rows_read(rows.len());
        Ok(rows)
    }

    /// One keyset page of entries ordered by `mcp_name` ascending: the rows strictly after
    /// `after` (or from the start), at most `limit` rows, full schema parsed only for the
    /// page (H-2).
    pub fn list_entries_page_after(
        &self,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Vec<EntryRow>> {
        let conn = self.lock();
        let rows = match after {
            Some(after) => {
                let sql = format!(
                    "SELECT {} FROM entries WHERE mcp_name > ?1 ORDER BY mcp_name ASC LIMIT ?2",
                    EntryRow::COLUMNS
                );
                let mut stmt = conn.prepare(&sql)?;
                let mapped = stmt.query_map(params![after, limit as i64], EntryRow::from_row)?;
                mapped.collect::<rusqlite::Result<Vec<_>>>()?
            }
            None => {
                let sql = format!(
                    "SELECT {} FROM entries ORDER BY mcp_name ASC LIMIT ?1",
                    EntryRow::COLUMNS
                );
                let mut stmt = conn.prepare(&sql)?;
                let mapped = stmt.query_map(params![limit as i64], EntryRow::from_row)?;
                mapped.collect::<rusqlite::Result<Vec<_>>>()?
            }
        };
        self.count_entry_rows_read(rows.len());
        Ok(rows)
    }

    /// One keyset page of entries ordered by `sort_price` ascending, ties `mcp_name`
    /// ascending (D105), for `admin_tools_list` (D299): the rows strictly after the cursor
    /// entry `after` (the last `mcp_name` of the previous page), at most `limit` rows. An
    /// unknown cursor yields an empty page; only the page's schemas are parsed.
    pub fn list_entries_page_after_price(
        &self,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Vec<EntryRow>> {
        let conn = self.lock();
        let rows = match after {
            Some(after) => {
                let anchor: Option<(f64, String)> = conn
                    .query_row(
                        "SELECT sort_price, mcp_name FROM entries WHERE mcp_name = ?1",
                        params![after],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()?;
                let Some((sort_price, mcp_name)) = anchor else {
                    return Ok(Vec::new());
                };
                let sql = format!(
                    "SELECT {} FROM entries WHERE sort_price > ?1 OR (sort_price = ?1 AND mcp_name > ?2) ORDER BY sort_price ASC, mcp_name ASC LIMIT ?3",
                    EntryRow::COLUMNS
                );
                let mut stmt = conn.prepare(&sql)?;
                let mapped = stmt.query_map(
                    params![sort_price, mcp_name, limit as i64],
                    EntryRow::from_row,
                )?;
                mapped.collect::<rusqlite::Result<Vec<_>>>()?
            }
            None => {
                let sql = format!(
                    "SELECT {} FROM entries ORDER BY sort_price ASC, mcp_name ASC LIMIT ?1",
                    EntryRow::COLUMNS
                );
                let mut stmt = conn.prepare(&sql)?;
                let mapped = stmt.query_map(params![limit as i64], EntryRow::from_row)?;
                mapped.collect::<rusqlite::Result<Vec<_>>>()?
            }
        };
        self.count_entry_rows_read(rows.len());
        Ok(rows)
    }

    /// Number of entries matching `filter` (D336).
    pub fn count_entries_filtered(&self, filter: &EntryFilter<'_>) -> Result<usize> {
        let conn = self.lock();
        let (clauses, params) = filter.sql();
        let where_sql = if clauses.is_empty() {
            String::new()
        } else {
            format!(" WHERE {clauses}")
        };
        let sql = format!("SELECT COUNT(*) FROM entries e{where_sql}");
        let count: i64 =
            conn.query_row(&sql, rusqlite::params_from_iter(params.iter()), |row| {
                row.get(0)
            })?;
        Ok(count as usize)
    }

    /// One keyset page of entries matching `filter`, ordered by `sort_price` ascending,
    /// ties `mcp_name` ascending, strictly after cursor `after` (D299/D336): the filtered
    /// analogue of [`Db::list_entries_page_after_price`].
    pub fn list_entries_page_filtered_after_price(
        &self,
        filter: &EntryFilter<'_>,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Vec<EntryRow>> {
        let conn = self.lock();
        let (clauses, filter_params) = filter.sql();
        let mut binds: Vec<rusqlite::types::Value> = Vec::new();
        let sql = match after {
            Some(after) => {
                let anchor: Option<(f64, String)> = conn
                    .query_row(
                        "SELECT sort_price, mcp_name FROM entries WHERE mcp_name = ?1",
                        params![after],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()?;
                let Some((sort_price, mcp_name)) = anchor else {
                    return Ok(Vec::new());
                };
                let mut condition =
                    "(e.sort_price > ? OR (e.sort_price = ? AND e.mcp_name > ?))".to_string();
                if !clauses.is_empty() {
                    condition.push_str(&format!(" AND {clauses}"));
                }
                binds.push(rusqlite::types::Value::Real(sort_price));
                binds.push(rusqlite::types::Value::Real(sort_price));
                binds.push(rusqlite::types::Value::Text(mcp_name));
                binds.extend(filter_params);
                binds.push(rusqlite::types::Value::Integer(limit as i64));
                format!(
                    "SELECT {} FROM entries e WHERE {condition} ORDER BY e.sort_price ASC, e.mcp_name ASC LIMIT ?",
                    entry_row_columns("e")
                )
            }
            None => {
                let where_sql = if clauses.is_empty() {
                    String::new()
                } else {
                    format!(" WHERE {clauses}")
                };
                binds.extend(filter_params);
                binds.push(rusqlite::types::Value::Integer(limit as i64));
                format!(
                    "SELECT {} FROM entries e{where_sql} ORDER BY e.sort_price ASC, e.mcp_name ASC LIMIT ?",
                    entry_row_columns("e")
                )
            }
        };
        let mut stmt = conn.prepare(&sql)?;
        let mapped =
            stmt.query_map(rusqlite::params_from_iter(binds.iter()), EntryRow::from_row)?;
        let rows = mapped.collect::<rusqlite::Result<Vec<_>>>()?;
        self.count_entry_rows_read(rows.len());
        Ok(rows)
    }

    /// Number of entries matching FTS `query` and `filter` (D336): the real match count
    /// for `admin_tools_list?q=` page metadata.
    pub fn count_entries_fts_filtered(
        &self,
        query: &str,
        filter: &EntryFilter<'_>,
    ) -> Result<usize> {
        let Some(match_expr) = fts_match_expr(query) else {
            return Ok(0);
        };
        let conn = self.lock();
        let (clauses, filter_params) = filter.sql();
        let mut binds = vec![rusqlite::types::Value::Text(match_expr)];
        binds.extend(filter_params);
        let where_extra = if clauses.is_empty() {
            String::new()
        } else {
            format!(" AND {clauses}")
        };
        let sql = format!(
            "SELECT COUNT(*) FROM entries_fts JOIN entries e ON e.mcp_name = entries_fts.mcp_name WHERE entries_fts MATCH ?{where_extra}"
        );
        let count: i64 = conn.query_row(&sql, rusqlite::params_from_iter(binds.iter()), |row| {
            row.get(0)
        })?;
        Ok(count as usize)
    }

    /// One offset page of entries matching FTS `query` and `filter` in `search_tool`
    /// ranking order (known price first, weighted bm25 ascending, `sort_price`,
    /// `mcp_name`), returning the full `EntryRow`s (D336).
    pub fn search_entries_fts_filtered_page(
        &self,
        query: &str,
        filter: &EntryFilter<'_>,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<EntryRow>> {
        let Some(match_expr) = fts_match_expr(query) else {
            return Ok(Vec::new());
        };
        let conn = self.lock();
        let (clauses, filter_params) = filter.sql();
        let mut binds = vec![rusqlite::types::Value::Text(match_expr)];
        binds.extend(filter_params);
        binds.push(rusqlite::types::Value::Integer(limit as i64));
        binds.push(rusqlite::types::Value::Integer(offset as i64));
        let where_extra = if clauses.is_empty() {
            String::new()
        } else {
            format!(" AND {clauses}")
        };
        let sql = format!(
            "SELECT {} FROM entries_fts JOIN entries e ON e.mcp_name = entries_fts.mcp_name WHERE entries_fts MATCH ?{where_extra} ORDER BY (e.sort_price >= 1e30) ASC, bm25(entries_fts, 1.0, 8.0, 1.0, 8.0, 0.2) ASC, e.sort_price ASC, entries_fts.mcp_name ASC LIMIT ? OFFSET ?",
            entry_row_columns("e")
        );
        let mut stmt = conn.prepare(&sql)?;
        let mapped =
            stmt.query_map(rusqlite::params_from_iter(binds.iter()), EntryRow::from_row)?;
        let rows = mapped.collect::<rusqlite::Result<Vec<_>>>()?;
        self.count_entry_rows_read(rows.len());
        Ok(rows)
    }

    /// Lightweight metadata of every entry, ordered by `mcp_name` (H-2): no schema JSON
    /// is parsed.
    pub fn list_entry_meta(&self) -> Result<Vec<EntryMeta>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT mcp_name, local_name, description, tags FROM entries ORDER BY mcp_name ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let tags_json: String = row.get(3)?;
            let tags: Vec<String> = serde_json::from_str(&tags_json).map_err(|error| {
                rusqlite::Error::FromSqlConversionFailure(
                    3,
                    rusqlite::types::Type::Text,
                    Box::new(error),
                )
            })?;
            Ok(EntryMeta {
                mcp_name: row.get(0)?,
                local_name: row.get(1)?,
                description: row.get(2)?,
                tags,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// True when an entry with this registered `mcp_name` exists (no schema parsed).
    pub fn entry_mcp_name_exists(&self, mcp_name: &str) -> Result<bool> {
        let conn = self.lock();
        let found: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM entries WHERE mcp_name = ?1",
                params![mcp_name],
                |row| row.get(0),
            )
            .optional()?;
        Ok(found.is_some())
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
    /// Sets the per-entry `timeout_ms` of a model row (D248, catalog ingest).
    pub fn set_model_timeout_ms(
        &self,
        plugin_key: &str,
        surface: Surface,
        declared_name: &str,
        timeout_ms: Option<i64>,
    ) -> Result<bool> {
        let conn = self.lock();
        let updated = conn.execute(
            "UPDATE models SET timeout_ms = ?4
             WHERE plugin_key = ?1 AND surface = ?2 AND declared_name = ?3",
            params![plugin_key, surface.as_str(), declared_name, timeout_ms],
        )?;
        self.bump_catalog_generation();
        Ok(updated > 0)
    }

    /// Sets the per-entry `timeout_ms` of an entry row (D248, catalog ingest).
    pub fn set_entry_timeout_ms(
        &self,
        plugin_key: &str,
        kind: EntryKind,
        local_name: &str,
        timeout_ms: Option<i64>,
    ) -> Result<bool> {
        let conn = self.lock();
        let updated = conn.execute(
            "UPDATE entries SET timeout_ms = ?4
             WHERE plugin_key = ?1 AND kind = ?2 AND local_name = ?3",
            params![plugin_key, kind.as_str(), local_name, timeout_ms],
        )?;
        self.bump_catalog_generation();
        Ok(updated > 0)
    }

    /// Per-model `timeout_ms` overrides of one plugin as `(surface, declared_name, timeout_ms)`
    /// for rebuilding the admin descriptor view from catalog rows (D299).
    pub fn list_model_timeouts(
        &self,
        plugin_key: &str,
    ) -> Result<Vec<(Surface, String, Option<i64>)>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT surface, declared_name, timeout_ms FROM models WHERE plugin_key = ?1",
        )?;
        let rows = stmt.query_map(params![plugin_key], |row| {
            let surface: String = row.get(0)?;
            let declared_name: String = row.get(1)?;
            let timeout_ms: Option<i64> = row.get(2)?;
            Ok((surface, declared_name, timeout_ms))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (surface, declared_name, timeout_ms) = row?;
            out.push((
                surface.parse().map_err(StoreError::Data)?,
                declared_name,
                timeout_ms,
            ));
        }
        Ok(out)
    }

    /// Per-entry `timeout_ms` overrides of one plugin as `(kind, local_name, timeout_ms)`
    /// for rebuilding the admin descriptor view from catalog rows (D299).
    pub fn list_entry_timeouts(
        &self,
        plugin_key: &str,
    ) -> Result<Vec<(EntryKind, String, Option<i64>)>> {
        let conn = self.lock();
        let mut stmt =
            conn.prepare("SELECT kind, local_name, timeout_ms FROM entries WHERE plugin_key = ?1")?;
        let rows = stmt.query_map(params![plugin_key], |row| {
            let kind: String = row.get(0)?;
            let local_name: String = row.get(1)?;
            let timeout_ms: Option<i64> = row.get(2)?;
            Ok((kind, local_name, timeout_ms))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (kind, local_name, timeout_ms) = row?;
            out.push((
                kind.parse().map_err(StoreError::Data)?,
                local_name,
                timeout_ms,
            ));
        }
        Ok(out)
    }

    /// Row counts and per-row `timeout_ms` totals of one plugin's catalog (D298): lets the
    /// idempotent re-describe fast path detect rows the old host wrote without timeout
    /// columns and rewrite them, while still skipping the full write when they match.
    pub fn catalog_timeout_digest(&self, plugin_key: &str) -> Result<CatalogTimeoutDigest> {
        let conn = self.lock();
        let (models, model_timeouts, model_timeout_sum): (i64, i64, i64) = conn.query_row(
            "SELECT COUNT(*),
                    COALESCE(SUM(CASE WHEN timeout_ms IS NOT NULL THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(COALESCE(timeout_ms, 0)), 0)
             FROM models WHERE plugin_key = ?1",
            params![plugin_key],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        let (entries, entry_timeouts, entry_timeout_sum): (i64, i64, i64) = conn.query_row(
            "SELECT COUNT(*),
                    COALESCE(SUM(CASE WHEN timeout_ms IS NOT NULL THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(COALESCE(timeout_ms, 0)), 0)
             FROM entries WHERE plugin_key = ?1",
            params![plugin_key],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        let mut model_timeout_hash: i64 = 0;
        {
            let mut stmt = conn.prepare(
                "SELECT surface, declared_name, timeout_ms FROM models WHERE plugin_key = ?1",
            )?;
            let rows = stmt.query_map(params![plugin_key], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                ))
            })?;
            for row in rows {
                let (surface, declared_name, timeout_ms) = row?;
                let identity = format!("model|{surface}|{declared_name}");
                model_timeout_hash =
                    model_timeout_hash.wrapping_add(timeout_row_hash(&identity, timeout_ms));
            }
        }
        let mut entry_timeout_hash: i64 = 0;
        {
            let mut stmt = conn.prepare(
                "SELECT kind, local_name, timeout_ms FROM entries WHERE plugin_key = ?1",
            )?;
            let rows = stmt.query_map(params![plugin_key], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                ))
            })?;
            for row in rows {
                let (kind, local_name, timeout_ms) = row?;
                let identity = format!("entry|{kind}|{local_name}");
                entry_timeout_hash =
                    entry_timeout_hash.wrapping_add(timeout_row_hash(&identity, timeout_ms));
            }
        }
        Ok(CatalogTimeoutDigest {
            models,
            model_timeouts,
            model_timeout_sum,
            entries,
            entry_timeouts,
            entry_timeout_sum,
            model_timeout_hash,
            entry_timeout_hash,
        })
    }

    /// One entry's per-entry `timeout_ms` override (D248); `None` = absent.
    pub fn entry_timeout_ms(
        &self,
        plugin_key: &str,
        kind: EntryKind,
        local_name: &str,
    ) -> Result<Option<i64>> {
        let conn = self.lock();
        let sql = "SELECT timeout_ms FROM entries WHERE plugin_key = ?1 AND kind = ?2 AND local_name = ?3";
        let row = conn
            .query_row(sql, params![plugin_key, kind.as_str(), local_name], |row| {
                row.get::<_, Option<i64>>(0)
            })
            .optional()?;
        Ok(row.flatten())
    }

    pub fn chain_targets(&self, surface: Surface, canonical_name: &str) -> Result<Vec<TargetRow>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT p.id, m.plugin_key, m.surface, m.declared_name, m.sort_price, m.timeout_ms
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
                row.get::<_, Option<i64>>(5)?,
            ))
        })?;
        let mut targets = Vec::new();
        for row in rows {
            let (plugin_id, plugin_key, surface, declared_name, sort_price, timeout_ms) = row?;
            targets.push(TargetRow {
                plugin_id,
                plugin_key,
                surface: surface.parse().map_err(StoreError::Data)?,
                declared_name,
                sort_price,
                timeout_ms,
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

    /// `search_tool` over `entries_fts` (D104, D204, D242): the query is split into word
    /// tokens, stopwords/short tokens dropped (falling back to the raw tokens when every
    /// token is a stopword), and each token becomes an FTS5 phrase ORed together so a
    /// natural query matches rather than requiring every word. Tokens of at least 4 chars
    /// are prefix phrases (`"imag"*`); shorter tokens (`cat`) are exact phrases so they do
    /// not prefix-match unrelated words (`catalog`, `category`). `bm25` weights `name` and
    /// `tags` 8× over `description` (and 4× over `mcp_name`, 40× over `schema_text`) so a
    /// name/tag match outranks a description-only match; empty query → no results; `limit`
    /// clamped to 1..=50. Entries with a known price (`sort_price` below the unknown
    /// sentinel) rank before unknown-price entries, then weighted `bm25` ascending, then
    /// `sort_price` ascending, ties `mcp_name` ascending; `name` = `mcp_name`.
    pub fn search_entries_fts(&self, query: &str, limit: i64) -> Result<Vec<SearchRow>> {
        let Some(match_expr) = fts_match_expr(query) else {
            return Ok(Vec::new());
        };
        let limit = limit.clamp(1, 50);
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT entries_fts.mcp_name, e.description, p.id,
                    bm25(entries_fts, 1.0, 8.0, 1.0, 8.0, 0.2), e.price, e.sort_price
             FROM entries_fts
             JOIN entries e ON e.mcp_name = entries_fts.mcp_name
             JOIN plugins p ON p.plugin_key = e.plugin_key
             WHERE entries_fts MATCH ?1
             ORDER BY (e.sort_price >= 1e30) ASC,
                      bm25(entries_fts, 1.0, 8.0, 1.0, 8.0, 0.2) ASC,
                      e.sort_price ASC, entries_fts.mcp_name ASC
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
    let old_mcp_names = plugin_fts_names(conn, plugin_key)?;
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
    refresh_plugin_fts_tx(conn, plugin_key, &old_mcp_names)?;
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

/// The `mcp_name`s currently indexed for `plugin_key` (M-1: captured before a replace so
/// only this plugin's FTS rows are deleted).
pub(crate) fn plugin_fts_names(conn: &Connection, plugin_key: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare("SELECT mcp_name FROM entries WHERE plugin_key = ?1")?;
    let rows = stmt.query_map(params![plugin_key], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn delete_fts_names(conn: &Connection, names: &[String]) -> Result<()> {
    for name in names {
        conn.execute("DELETE FROM entries_fts WHERE mcp_name = ?1", params![name])?;
    }
    Ok(())
}

fn insert_fts_for_plugin(conn: &Connection, plugin_key: &str) -> Result<()> {
    let rows: Vec<(String, String, String, String, String)> = {
        let mut stmt = conn.prepare(
            "SELECT mcp_name, local_name, description, tags, input_schema FROM entries WHERE plugin_key = ?1",
        )?;
        let mapped = stmt.query_map(params![plugin_key], |row| {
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

/// Incrementally replaces one plugin's FTS rows: delete the old `mcp_name` set, insert the
/// plugin's current entries (M-1). Must run inside the caller's transaction.
pub(crate) fn refresh_plugin_fts_tx(
    conn: &Connection,
    plugin_key: &str,
    old_mcp_names: &[String],
) -> Result<()> {
    delete_fts_names(conn, old_mcp_names)?;
    insert_fts_for_plugin(conn, plugin_key)?;
    set_fts_schema_version_tx(conn)?;
    Ok(())
}

/// Deletes the FTS rows for a removed plugin's `mcp_name` set (M-1).
pub(crate) fn remove_plugin_fts_tx(conn: &Connection, old_mcp_names: &[String]) -> Result<()> {
    delete_fts_names(conn, old_mcp_names)
}

/// Rebuilds `entries_fts` from `entries` (D104, boot full rebuild). Must run inside the
/// caller's transaction.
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
    set_fts_schema_version_tx(conn)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rows::{ModelRow, PluginRow};
    use atomic_router_shared::surface::{PluginSource, PluginStatus};
    use serde_json::json;

    fn temp_db() -> (tempfile::TempDir, Db) {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Db::open(&dir.path().join("router.sqlite3")).expect("open");
        (dir, db)
    }

    fn plugin(key: &str) -> PluginRow {
        PluginRow {
            id: key.to_string(),
            plugin_key: key.to_string(),
            slug: atomic_router_shared::naming::slug(key),
            source: PluginSource::Local,
            source_ref: "/tmp/x.wasm".to_string(),
            version: None,
            sha256: "00".to_string(),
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

    fn entry(plugin_key: &str, index: usize) -> EntryRow {
        let name = format!("{plugin_key}_tool{index:05}");
        let price = Price {
            currency: "USD".to_string(),
            rules: vec![],
        };
        EntryRow {
            plugin_key: plugin_key.to_string(),
            kind: EntryKind::Tool,
            local_name: format!("tool{index:05}"),
            mcp_name: atomic_router_shared::naming::mcp_name(plugin_key, &name),
            description: format!("synthetic tool {index}"),
            input_schema: json!({"type": "object", "properties": {"x": {"type": "string"}}}),
            output_schema: None,
            tags: vec!["synthetic".to_string()],
            plugin_price: price.clone(),
            price,
            price_source: PriceSource::Plugin,
            sort_price: atomic_router_shared::price::SORT_PRICE_NONE,
            refreshed_at: 1,
        }
    }

    #[test]
    fn large_catalog_page_loads_only_the_page_rows() {
        let (_dir, db) = temp_db();
        db.insert_plugin(&plugin("local:big")).unwrap();
        let entries: Vec<EntryRow> = (0..5000).map(|i| entry("local:big", i)).collect();
        db.replace_entries("local:big", &entries).unwrap();
        db.reset_entry_rows_read();
        let page = db
            .list_entries_page_after(Some(&entries[99].mcp_name), 100)
            .unwrap();
        assert_eq!(page.len(), 100);
        assert_eq!(page[0].mcp_name, entries[100].mcp_name);
        assert_eq!(page[99].mcp_name, entries[199].mcp_name);
        // H-2: only the requested page's rows were parsed (schemas included).
        assert_eq!(db.entry_rows_read(), 100);
        // Metadata read parses no schema rows at all.
        let meta = db.list_entry_meta().unwrap();
        assert_eq!(meta.len(), 5000);
        assert_eq!(meta[0].mcp_name, entries[0].mcp_name);
    }

    #[test]
    fn fts_incremental_replace_and_delete_keep_other_plugins() {
        let (_dir, db) = temp_db();
        db.insert_plugin(&plugin("local:a")).unwrap();
        db.insert_plugin(&plugin("local:b")).unwrap();
        let a1 = vec![entry("local:a", 1), entry("local:a", 2)];
        db.replace_entries("local:a", &a1).unwrap();
        let b1 = vec![entry("local:b", 1)];
        db.replace_entries("local:b", &b1).unwrap();
        assert_eq!(db.search_entries_fts("synthetic", 10).unwrap().len(), 3);
        // Replacing plugin A drops only A's old entries from the FTS index.
        let a2 = vec![entry("local:a", 3)];
        db.replace_entries("local:a", &a2).unwrap();
        let hits = db.search_entries_fts("synthetic", 50).unwrap();
        let names: Vec<&str> = hits.iter().map(|row| row.name.as_str()).collect();
        assert!(names.contains(&a2[0].mcp_name.as_str()), "{names:?}");
        assert!(names.contains(&b1[0].mcp_name.as_str()), "{names:?}");
        assert!(!names.contains(&a1[0].mcp_name.as_str()), "{names:?}");
        assert_eq!(hits.len(), 2);
        // Deleting plugin A removes its FTS rows and leaves B's searchable.
        assert!(db.delete_plugin("local:a").unwrap());
        let hits = db.search_entries_fts("synthetic", 50).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].name, b1[0].mcp_name);
    }

    #[test]
    fn search_boosts_name_tags_and_matches_short_tokens_exactly() {
        let (_dir, db) = temp_db();
        db.insert_plugin(&plugin("local:rank")).unwrap();
        let priced = Price {
            currency: "USD".to_string(),
            rules: vec![],
        };
        let row = |local: &str, description: &str, tags: &[&str]| EntryRow {
            plugin_key: "local:rank".to_string(),
            kind: EntryKind::Tool,
            local_name: local.to_string(),
            mcp_name: atomic_router_shared::naming::mcp_name("local:rank", local),
            description: description.to_string(),
            input_schema: json!({"type": "object"}),
            output_schema: None,
            tags: tags.iter().map(|tag| tag.to_string()).collect(),
            plugin_price: priced.clone(),
            price: priced.clone(),
            price_source: PriceSource::Plugin,
            sort_price: 0.01,
            refreshed_at: 1,
        };
        let entries = vec![
            row(
                "catalog_search",
                "Browse the category catalog",
                &["catalog"],
            ),
            row("image_notes", "Generate an image from notes", &["notes"]),
            row("image_generate", "Generate an image", &["image", "media"]),
        ];
        db.replace_entries("local:rank", &entries).unwrap();

        // Name/tag hits outrank a description-only hit; the short token `cat` is exact, so
        // catalog/category do not match it.
        let hits = db
            .search_entries_fts("generate an image of a cat", 10)
            .unwrap();
        let names: Vec<&str> = hits.iter().map(|hit| hit.name.as_str()).collect();
        assert_eq!(names[0], entries[2].mcp_name, "{names:?}");
        assert!(names.contains(&entries[1].mcp_name.as_str()), "{names:?}");
        assert!(!names.contains(&entries[0].mcp_name.as_str()), "{names:?}");
        assert_eq!(db.search_entries_fts("cat", 10).unwrap().len(), 0);
        // Longer tokens still prefix-match (`generat*` -> Generate).
        assert_eq!(db.search_entries_fts("generat", 10).unwrap().len(), 2);
    }

    #[test]
    fn replace_models_recomputes_aliases_in_the_same_transaction() {
        let (_dir, db) = temp_db();
        db.insert_plugin(&plugin("local:alias")).unwrap();
        db.set_alias("old-name", "new-name", 1).unwrap();
        let price = Price {
            currency: "USD".to_string(),
            rules: vec![],
        };
        let model = ModelRow {
            plugin_key: "local:alias".to_string(),
            surface: Surface::Chat,
            declared_name: "old-name".to_string(),
            name: "old-name".to_string(),
            capabilities: vec![],
            plugin_price: price.clone(),
            price,
            price_source: PriceSource::Plugin,
            sort_price: 1.0,
            refreshed_at: 1,
        };
        db.replace_models("local:alias", &[model]).unwrap();
        let models = db.list_models().unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].name, "new-name");
    }

    #[test]
    fn list_entries_page_after_price_orders_by_sort_price_then_mcp_name() {
        let (_dir, db) = temp_db();
        db.insert_plugin(&plugin("local:ord")).unwrap();
        let mut entries: Vec<EntryRow> = (0..6).map(|i| entry("local:ord", i)).collect();
        // Deliberate tie on sort_price 0.1 between indices 1 and 2.
        let prices = [0.5, 0.1, 0.1, 1e30, 0.2, 0.1];
        for (row, price) in entries.iter_mut().zip(prices) {
            row.sort_price = price;
        }
        entries.sort_by(|a, b| a.mcp_name.cmp(&b.mcp_name));
        db.replace_entries("local:ord", &entries).unwrap();

        let first = db.list_entries_page_after_price(None, 2).unwrap();
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].sort_price, 0.1);
        assert_eq!(first[1].sort_price, 0.1);
        assert!(first[0].mcp_name < first[1].mcp_name);

        let mut seen: Vec<String> = first.iter().map(|row| row.mcp_name.clone()).collect();
        let mut cursor = seen.last().cloned();
        db.reset_entry_rows_read();
        while let Some(after) = cursor {
            let page = db.list_entries_page_after_price(Some(&after), 2).unwrap();
            if page.is_empty() {
                break;
            }
            assert!(page.len() <= 2);
            for row in &page {
                assert!(seen.last().is_none_or(|last| row.mcp_name != *last));
                seen.push(row.mcp_name.clone());
            }
            cursor = page.last().map(|row| row.mcp_name.clone());
        }
        assert_eq!(seen.len(), entries.len());
        let unique: std::collections::HashSet<&String> = seen.iter().collect();
        assert_eq!(unique.len(), entries.len(), "no duplicates across pages");
        let mut expected: Vec<String> = entries.iter().map(|row| row.mcp_name.clone()).collect();
        expected.sort_by(|a, b| {
            let left = entries.iter().find(|row| &row.mcp_name == a).unwrap();
            let right = entries.iter().find(|row| &row.mcp_name == b).unwrap();
            left.sort_price
                .partial_cmp(&right.sort_price)
                .unwrap()
                .then_with(|| left.mcp_name.cmp(&right.mcp_name))
        });
        assert_eq!(seen, expected);
        // Keyset pages parse only their own rows (plus the cursor lookup reads no schema).
        assert!(db.entry_rows_read() <= 6);

        // An unknown cursor yields an empty page.
        assert!(
            db.list_entries_page_after_price(Some("missing__entry"), 10)
                .unwrap()
                .is_empty()
        );
        assert_eq!(db.count_entries().unwrap(), entries.len());
    }

    #[test]
    fn ensure_entries_fts_skips_up_to_date_index_and_rebuilds_when_stale() {
        let (_dir, db) = temp_db();
        db.insert_plugin(&plugin("local:fts")).unwrap();
        let entries: Vec<EntryRow> = (0..3).map(|i| entry("local:fts", i)).collect();
        db.replace_entries("local:fts", &entries).unwrap();
        // Writer stamped the schema version; version + counts match → skip.
        assert!(!db.ensure_entries_fts().unwrap());
        assert_eq!(db.search_entries_fts("synthetic", 10).unwrap().len(), 3);

        // Row count mismatch (stale/incomplete index) → rebuild.
        db.lock()
            .execute(
                "DELETE FROM entries_fts WHERE mcp_name = ?1",
                params![&entries[0].mcp_name],
            )
            .unwrap();
        assert_eq!(db.search_entries_fts("synthetic", 10).unwrap().len(), 2);
        assert!(db.ensure_entries_fts().unwrap());
        assert_eq!(db.search_entries_fts("synthetic", 10).unwrap().len(), 3);
        assert!(!db.ensure_entries_fts().unwrap());

        // Schema version mismatch → rebuild even when counts match.
        db.lock()
            .execute(
                "UPDATE meta SET value = '0' WHERE key = 'fts_schema_version'",
                [],
            )
            .unwrap();
        assert!(db.ensure_entries_fts().unwrap());
        let stored: String = db
            .lock()
            .query_row(
                "SELECT value FROM meta WHERE key = 'fts_schema_version'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored, FTS_SCHEMA_VERSION.to_string());
        assert!(!db.ensure_entries_fts().unwrap());
    }

    #[test]
    fn journal_size_limit_is_set_on_open_and_wal_truncate_runs() {
        let (_dir, db) = temp_db();
        let limit: i64 = db
            .lock()
            .query_row("PRAGMA journal_size_limit", [], |row| row.get(0))
            .unwrap();
        assert_eq!(limit, 67_108_864);
        assert_eq!(limit, crate::db::JOURNAL_SIZE_LIMIT_BYTES);
        db.truncate_wal();
    }

    #[test]
    fn search_ranks_usd_only_prices_by_the_sort_price_fallback() {
        let (_dir, db) = temp_db();
        db.insert_plugin(&plugin("local:usd")).unwrap();
        let tool = |local: &str, price: Price| EntryRow {
            plugin_key: "local:usd".to_string(),
            kind: EntryKind::Tool,
            local_name: local.to_string(),
            mcp_name: atomic_router_shared::naming::mcp_name("local:usd", local),
            description: "synthetic usd rank".to_string(),
            input_schema: json!({"type": "object"}),
            output_schema: None,
            tags: vec!["synthetic".to_string()],
            sort_price: atomic_router_shared::price::sort_price(Surface::Tool, &price),
            plugin_price: price.clone(),
            price,
            price_source: PriceSource::Plugin,
            refreshed_at: 1,
        };
        let usd_only = Price {
            currency: "USD".to_string(),
            rules: vec![atomic_router_shared::price::PriceRule {
                measure: "usd".to_string(),
                rate: 1.0,
                per: 1.0,
            }],
        };
        let cheap = Price {
            currency: "USD".to_string(),
            rules: vec![atomic_router_shared::price::PriceRule {
                measure: "calls".to_string(),
                rate: 0.01,
                per: 1.0,
            }],
        };
        let unknown = Price {
            currency: "USD".to_string(),
            rules: vec![],
        };
        let entries = vec![
            tool("unknown", unknown),
            tool("usd_only", usd_only),
            tool("cheap", cheap),
        ];
        // The usd-only row is priced by the D294 fallback (1/1), not the sentinel.
        assert_eq!(
            entries[0].sort_price,
            atomic_router_shared::price::SORT_PRICE_NONE
        );
        assert_eq!(entries[1].sort_price, 1.0);
        assert_eq!(entries[2].sort_price, 0.01);
        db.replace_entries("local:usd", &entries).unwrap();
        let hits = db.search_entries_fts("synthetic", 10).unwrap();
        let names: Vec<&str> = hits.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                entries[2].mcp_name.as_str(),
                entries[1].mcp_name.as_str(),
                entries[0].mcp_name.as_str(),
            ]
        );
    }

    #[test]
    fn timeout_digest_detects_swapped_per_row_timeouts() {
        let (_dir, db) = temp_db();
        db.insert_plugin(&plugin("local:digest")).unwrap();
        let entries: Vec<EntryRow> = (0..2).map(|i| entry("local:digest", i)).collect();
        db.replace_entries("local:digest", &entries).unwrap();
        db.lock()
            .execute(
                "UPDATE entries SET timeout_ms = CASE local_name WHEN ?1 THEN 100 WHEN ?2 THEN 200 END WHERE plugin_key = 'local:digest'",
                params![entries[0].local_name, entries[1].local_name],
            )
            .unwrap();
        let before = db.catalog_timeout_digest("local:digest").unwrap();
        assert_eq!((before.entry_timeouts, before.entry_timeout_sum), (2, 300));
        // Swapping the per-row timeouts keeps counts and sums identical but changes the hash.
        db.lock()
            .execute(
                "UPDATE entries SET timeout_ms = CASE local_name WHEN ?1 THEN 200 WHEN ?2 THEN 100 END WHERE plugin_key = 'local:digest'",
                params![entries[0].local_name, entries[1].local_name],
            )
            .unwrap();
        let after = db.catalog_timeout_digest("local:digest").unwrap();
        assert_eq!((after.entry_timeouts, after.entry_timeout_sum), (2, 300));
        assert_ne!(after.entry_timeout_hash, before.entry_timeout_hash);
        assert_ne!(after, before);
    }
}
