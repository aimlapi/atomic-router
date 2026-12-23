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
use atomic_router_shared::price::Price;
use atomic_router_shared::surface::{EntryKind, Surface};
use atomic_router_store::Db;
use serde_json::Value;

pub use ingest::{Prepared, prepare, validate_descriptor, write_catalog};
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

/// One catalog entry to merge into a chat request's `tools` (D88).
#[derive(Debug, Clone, PartialEq)]
pub struct ToolForMerge {
    pub mcp_name: String,
    pub description: String,
    pub input_schema: Value,
}

/// One opaque entry resolved by its registered MCP name (D90 addressing).
#[derive(Debug, Clone, PartialEq)]
pub struct ToolEntry {
    pub plugin_id: String,
    pub plugin_key: String,
    pub kind: EntryKind,
    pub local_name: String,
    pub price: Price,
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
                description: entry.description,
                input_schema: entry.input_schema,
            })
            .collect())
    }

    /// Resolves an opaque entry (tool or media) by its registered MCP name.
    pub fn tool_entry_by_mcp_name(&self, mcp_name: &str) -> Result<Option<ToolEntry>, RouterError> {
        let Some(entry) = self.db.get_entry_by_mcp_name(mcp_name).map_err(internal)? else {
            return Ok(None);
        };
        let Some(plugin) = self.db.get_plugin(&entry.plugin_key).map_err(internal)? else {
            return Ok(None);
        };
        Ok(Some(ToolEntry {
            plugin_id: plugin.id,
            plugin_key: entry.plugin_key,
            kind: entry.kind,
            local_name: entry.local_name,
            price: entry.price,
        }))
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
