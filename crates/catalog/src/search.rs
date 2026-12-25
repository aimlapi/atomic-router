//! `search_tool`: FTS5 `bm25` over `entries_fts` (data-shapes §6/§7, D70, D104, D204).
//!
//! Query handling lives in `store` (`Db::search_entries_fts`): word tokens are prefix
//! terms ORed together with stopwords dropped; empty query → no results; `limit` is
//! clamped to 1..=50; known-price entries rank before unknown-price ones, then `bm25`
//! ascending, then `sort_price`, ties `mcp_name` ascending; `name` is the registered
//! `mcp_name`.

use atomic_router_shared::error::RouterError;
use atomic_router_shared::price::Price;

use crate::{Catalog, internal};

/// One ranked `search_tool` result (data-shapes §6 `SearchItem`): includes the entry's
/// effective `price` and `sort_price` so a caller can compare cost (D143).
#[derive(Debug, Clone, PartialEq)]
pub struct SearchItem {
    pub name: String,
    pub description: String,
    pub plugin_id: String,
    pub score: f64,
    pub price: Price,
    pub sort_price: f64,
}

impl Catalog {
    /// Searches catalog entries for `query`, returning at most `limit` clamped 1..=50
    /// results (D70, D104).
    pub fn search_tool(&self, query: &str, limit: i64) -> Result<Vec<SearchItem>, RouterError> {
        let rows = self
            .db()
            .search_entries_fts(query, limit)
            .map_err(internal)?;
        Ok(rows
            .into_iter()
            .map(|row| SearchItem {
                name: row.name,
                description: row.description,
                plugin_id: row.plugin_id,
                score: row.score,
                price: row.price,
                sort_price: row.sort_price,
            })
            .collect())
    }
}
