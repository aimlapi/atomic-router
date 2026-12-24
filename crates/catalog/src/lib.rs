//! Descriptor ingestion, catalog snapshot, aliases, FTS5 search and refresh (P1, P2, P4).
//!
//! `Catalog` is the catalog-shaped handle the data plane holds: callers that may not
//! depend on `store` (egress/`routing`/`ingress`) read catalog facts through it.

pub mod ingest;
pub mod refresh;
pub mod search;
pub mod snapshot;

use std::sync::Arc;

use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::naming;
use atomic_router_shared::price::Price;
use atomic_router_shared::surface::{EntryKind, PriceSource, Surface};
use atomic_router_store::Db;
use serde_json::Value;

pub use ingest::{
    Prepared, apply_descriptor, catalog_ttl_s_from, dependencies_from, hosts_from, prepare,
    validate_descriptor, write_catalog,
};
pub use snapshot::descriptor_json;

pub(crate) fn internal(error: impl std::fmt::Display) -> RouterError {
    RouterError::new(ErrorKind::Internal, format!("catalog: {error}"))
}

/// One element of a fallback chain as the catalog exposes it (glossary "Target", D91).
#[derive(Debug, Clone, PartialEq)]
pub struct ChainTarget {
    pub plugin_id: String,
    pub plugin_key: String,
    pub surface: Surface,
    pub declared_name: String,
    pub sort_price: f64,
}

/// One catalog entry to merge into a chat request's `tools` (D88, D140).
#[derive(Debug, Clone, PartialEq)]
pub struct ToolForMerge {
    pub mcp_name: String,
    pub local_name: String,
    pub description: String,
    pub input_schema: Value,
    pub tags: Vec<String>,
}

/// One standardized-surface model row as the public `/v1/models?include=pricing` listing
/// needs it (D141).
#[derive(Debug, Clone, PartialEq)]
pub struct PublicModel {
    pub name: String,
    pub surface: Surface,
    pub declared_name: String,
    pub plugin_id: String,
    pub plugin_key: String,
    pub price: Price,
    pub price_source: PriceSource,
    pub sort_price: f64,
}

/// One opaque entry resolved by its registered MCP name (D90 addressing).
#[derive(Debug, Clone, PartialEq)]
pub struct ToolEntry {
    pub plugin_id: String,
    pub plugin_key: String,
    pub kind: EntryKind,
    pub local_name: String,
    pub mcp_name: String,
    pub input_schema: serde_json::Value,
    pub price: Price,
}

/// The outcome of resolving a requested MCP tool name (D137): the exact or normalized
/// registered `mcp_name`, else the declared plugin-local `manifest.name` when exactly one
/// catalog entry has it. Ambiguous carries the candidate registered names; not-found
/// carries the closest registered names (may be empty).
#[derive(Debug, Clone, PartialEq)]
pub enum ToolResolution {
    Found(ToolEntry),
    Ambiguous(Vec<String>),
    NotFound(Vec<String>),
}

fn edit_distance(left: &str, right: &str) -> usize {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    let mut current = vec![0usize; right.len() + 1];
    for (i, lc) in left.iter().enumerate() {
        current[0] = i + 1;
        for (j, rc) in right.iter().enumerate() {
            let cost = usize::from(lc != rc);
            current[j + 1] = (previous[j] + cost)
                .min(previous[j + 1] + 1)
                .min(current[j] + 1);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    previous[right.len()]
}

fn suggest_tool_names(query: &str, entries: &[atomic_router_store::rows::EntryRow]) -> Vec<String> {
    let threshold = (query.chars().count() / 3).max(2);
    let mut scored: Vec<(usize, &str)> = entries
        .iter()
        .map(|entry| {
            let local = naming::normalize_mcp_name(&entry.local_name);
            let distance = edit_distance(query, &entry.mcp_name).min(edit_distance(query, &local));
            (distance, entry.mcp_name.as_str())
        })
        .filter(|(distance, _)| *distance <= threshold)
        .collect();
    scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));
    scored
        .into_iter()
        .take(5)
        .map(|(_, name)| name.to_string())
        .collect()
}

/// Catalog-shaped reads over the store for the data plane.
#[derive(Clone)]
pub struct Catalog {
    db: Arc<Db>,
}

impl Catalog {
    pub fn new(db: Arc<Db>) -> Self {
        Self { db }
    }

    pub fn db(&self) -> &Arc<Db> {
        &self.db
    }

    /// Applies the single-step alias map to a client model name (D72).
    pub fn resolve_alias(&self, name: &str) -> Result<String, RouterError> {
        let alias = self.db.get_alias(name).map_err(internal)?;
        Ok(match alias {
            Some(alias) => alias.target,
            None => name.to_string(),
        })
    }

    /// Fallback-chain targets for `(surface, canonical name)`: ordered by `sort_price`,
    /// ties `plugin_id`, then `declared_name` (D91).
    pub fn chain(
        &self,
        surface: Surface,
        canonical: &str,
    ) -> Result<Vec<ChainTarget>, RouterError> {
        let rows = self
            .db
            .chain_targets(surface, canonical)
            .map_err(internal)?;
        Ok(rows
            .into_iter()
            .map(|row| ChainTarget {
                plugin_id: row.plugin_id,
                plugin_key: row.plugin_key,
                surface: row.surface,
                declared_name: row.declared_name,
                sort_price: row.sort_price,
            })
            .collect())
    }

    /// Distinct canonical names of standardized-surface models, sorted ascending.
    pub fn canonical_models(&self) -> Result<Vec<String>, RouterError> {
        self.db.canonical_model_names().map_err(internal)
    }

    /// The effective price row of one model (for attempt cost computation, D62).
    pub fn model_price(
        &self,
        plugin_key: &str,
        surface: Surface,
        declared_name: &str,
    ) -> Result<Option<Price>, RouterError> {
        Ok(self
            .db
            .get_model(plugin_key, surface, declared_name)
            .map_err(internal)?
            .map(|row| row.price))
    }

    /// Every catalog entry (tools and media) whose `mcp_name` may be merged into chat
    /// `tools`, ordered by `mcp_name` ascending (D88).
    pub fn tools_for_merge(&self) -> Result<Vec<ToolForMerge>, RouterError> {
        let mut entries = self.db.list_entries().map_err(internal)?;
        entries.sort_by(|a, b| a.mcp_name.cmp(&b.mcp_name));
        Ok(entries
            .into_iter()
            .map(|entry| ToolForMerge {
                mcp_name: entry.mcp_name,
                local_name: entry.local_name,
                description: entry.description,
                input_schema: entry.input_schema,
                tags: entry.tags,
            })
            .collect())
    }

    /// Standardized-surface model rows ordered by canonical name, then `sort_price`,
    /// `plugin_id`, `declared_name` (the routing comparator, D91), then `surface`,
    /// `plugin_key` — the first row per name is the cheapest fallback target
    /// (`/v1/models?include=pricing`, D141, D142).
    pub fn public_models(&self) -> Result<Vec<PublicModel>, RouterError> {
        let plugin_ids: std::collections::HashMap<String, String> = self
            .db
            .list_plugins()
            .map_err(internal)?
            .into_iter()
            .map(|plugin| (plugin.plugin_key, plugin.id))
            .collect();
        let mut rows: Vec<PublicModel> = self
            .db
            .list_models()
            .map_err(internal)?
            .into_iter()
            .filter(|row| !matches!(row.surface, Surface::Tool | Surface::Media))
            .map(|row| PublicModel {
                plugin_id: plugin_ids
                    .get(&row.plugin_key)
                    .cloned()
                    .unwrap_or_else(|| row.plugin_key.clone()),
                name: row.name,
                surface: row.surface,
                declared_name: row.declared_name,
                plugin_key: row.plugin_key,
                price: row.price,
                price_source: row.price_source,
                sort_price: row.sort_price,
            })
            .collect();
        rows.sort_by(|a, b| {
            a.name
                .cmp(&b.name)
                .then_with(|| a.sort_price.total_cmp(&b.sort_price))
                .then_with(|| a.plugin_id.cmp(&b.plugin_id))
                .then_with(|| a.declared_name.cmp(&b.declared_name))
                .then_with(|| a.surface.as_str().cmp(b.surface.as_str()))
                .then_with(|| a.plugin_key.cmp(&b.plugin_key))
        });
        Ok(rows)
    }

    /// Every alias as `(alias, target)` ordered by `alias` ascending (D72, D141).
    pub fn aliases(&self) -> Result<Vec<(String, String)>, RouterError> {
        Ok(self
            .db
            .list_aliases()
            .map_err(internal)?
            .into_iter()
            .map(|row| (row.alias, row.target))
            .collect())
    }

    fn tool_entry_from_row(
        &self,
        entry: atomic_router_store::rows::EntryRow,
    ) -> Result<Option<ToolEntry>, RouterError> {
        let Some(plugin) = self.db.get_plugin(&entry.plugin_key).map_err(internal)? else {
            return Ok(None);
        };
        Ok(Some(ToolEntry {
            plugin_id: plugin.id,
            plugin_key: entry.plugin_key,
            kind: entry.kind,
            local_name: entry.local_name,
            mcp_name: entry.mcp_name,
            input_schema: entry.input_schema,
            price: entry.price,
        }))
    }

    /// Resolves an opaque entry (tool or media) by its registered MCP name.
    pub fn tool_entry_by_mcp_name(&self, mcp_name: &str) -> Result<Option<ToolEntry>, RouterError> {
        let Some(entry) = self.db.get_entry_by_mcp_name(mcp_name).map_err(internal)? else {
            return Ok(None);
        };
        self.tool_entry_from_row(entry)
    }

    /// Resolves a requested tool name (D137): exact registered `mcp_name`, else a
    /// normalized registered name, else the declared plugin-local `manifest.name` when
    /// exactly one entry has it. Ambiguous local names return every candidate registered
    /// name; a miss returns the closest registered names for "did you mean" errors.
    pub fn resolve_tool(&self, name: &str) -> Result<ToolResolution, RouterError> {
        // Exact registered-name fast path (indexed); the full catalog scan is only needed
        // for a declared short name or a miss.
        if let Some(entry) = self.db.get_entry_by_mcp_name(name).map_err(internal)? {
            return Ok(match self.tool_entry_from_row(entry)? {
                Some(entry) => ToolResolution::Found(entry),
                None => ToolResolution::NotFound(Vec::new()),
            });
        }
        let wanted = naming::normalize_mcp_name(name);
        if wanted != name
            && let Some(entry) = self.db.get_entry_by_mcp_name(&wanted).map_err(internal)?
        {
            return Ok(match self.tool_entry_from_row(entry)? {
                Some(entry) => ToolResolution::Found(entry),
                None => ToolResolution::NotFound(Vec::new()),
            });
        }
        let entries = self.db.list_entries().map_err(internal)?;
        let declared: Vec<&atomic_router_store::rows::EntryRow> = entries
            .iter()
            .filter(|entry| naming::normalize_mcp_name(&entry.local_name) == wanted)
            .collect();
        match declared.as_slice() {
            [entry] => match self.tool_entry_from_row((*entry).clone())? {
                Some(entry) => Ok(ToolResolution::Found(entry)),
                None => Ok(ToolResolution::NotFound(Vec::new())),
            },
            [] => Ok(ToolResolution::NotFound(suggest_tool_names(
                &wanted, &entries,
            ))),
            many => {
                let mut candidates: Vec<String> =
                    many.iter().map(|entry| entry.mcp_name.clone()).collect();
                candidates.sort();
                Ok(ToolResolution::Ambiguous(candidates))
            }
        }
    }

    /// The host allowlist of an installed plugin (provider-contract.md).
    pub fn plugin_hosts(&self, plugin_key: &str) -> Result<Option<Vec<String>>, RouterError> {
        Ok(self
            .db
            .get_plugin(plugin_key)
            .map_err(internal)?
            .map(|plugin| plugin.hosts))
    }
}
