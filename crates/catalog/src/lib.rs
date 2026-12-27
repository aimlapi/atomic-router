//! Descriptor ingestion, catalog snapshot, aliases, FTS5 search and refresh (P1, P2, P4).
//!
//! `Catalog` is the catalog-shaped handle the data plane holds: callers that may not
//! depend on `store` (egress/`routing`/`ingress`) read catalog facts through it.

pub mod ingest;
pub mod refresh;
pub mod search;
pub mod snapshot;

use std::sync::{Arc, Mutex};

use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::naming;
use atomic_router_shared::price::{Price, SORT_PRICE_NONE};
use atomic_router_shared::surface::{EntryKind, PriceSource, Surface};
use atomic_router_store::Db;
use serde_json::Value;

pub use ingest::{
    Prepared, apply_descriptor, catalog_ttl_s_from, dependencies_from, descriptor_snapshot,
    hosts_from, prepare, validate_descriptor, write_catalog,
};
pub use snapshot::{DescriptorMode, descriptor_json};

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
    /// Per-entry `timeout_ms` override (`None` = absent, D248).
    pub timeout_ms: Option<i64>,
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
    /// Per-entry `timeout_ms` override (`None` = absent, D248).
    pub timeout_ms: Option<i64>,
}

/// The outcome of resolving a requested MCP tool name (D137, D201): the exact or
/// normalized registered `mcp_name`, a provider-qualified `<short>:<local_name>` (e.g.
/// `fal:image_generate`), else the declared plugin-local `manifest.name` when exactly one
/// catalog entry has it. Ambiguous carries the candidate registered names (priced/curated
/// first) plus a resolvable example name; not-found carries the closest registered names
/// (may be empty).
#[derive(Debug, Clone, PartialEq)]
pub enum ToolResolution {
    Found(ToolEntry),
    Ambiguous {
        candidates: Vec<String>,
        example: String,
    },
    NotFound(Vec<String>),
}

/// Ranking for suggestion/ambiguity lists (D201): entries with a known price (`sort_price`
/// below the unknown sentinel) come first, cheapest first, ties by `mcp_name`.
fn compare_rank(
    left: &atomic_router_store::rows::EntryRow,
    right: &atomic_router_store::rows::EntryRow,
) -> std::cmp::Ordering {
    (left.sort_price >= SORT_PRICE_NONE)
        .cmp(&(right.sort_price >= SORT_PRICE_NONE))
        .then_with(|| left.sort_price.total_cmp(&right.sort_price))
        .then_with(|| left.mcp_name.cmp(&right.mcp_name))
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
    let mut scored: Vec<(usize, &atomic_router_store::rows::EntryRow)> = entries
        .iter()
        .map(|entry| {
            let local = naming::normalize_mcp_name(&entry.local_name);
            let distance = edit_distance(query, &entry.mcp_name).min(edit_distance(query, &local));
            (distance, entry)
        })
        .filter(|(distance, _)| *distance <= threshold)
        .collect();
    // Closest match first; among equal distances prefer priced/curated entries (D201).
    scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| compare_rank(a.1, b.1)));
    scored
        .into_iter()
        .take(5)
        .map(|(_, entry)| entry.mcp_name.clone())
        .collect()
}

type EntryMetaCache = Arc<Mutex<Option<(u64, Arc<Vec<atomic_router_store::EntryMeta>>)>>>;
type AliasCache = Arc<Mutex<Option<(u64, Arc<std::collections::HashMap<String, String>>)>>>;
type ChainCache = Arc<
    Mutex<
        Option<(
            u64,
            std::collections::HashMap<(Surface, String), Arc<Vec<ChainTarget>>>,
        )>,
    >,
>;
type PublicModelsCache = Arc<Mutex<Option<(u64, Arc<Vec<PublicModel>>)>>>;

/// Catalog-shaped reads over the store for the data plane.
#[derive(Clone)]
pub struct Catalog {
    db: Arc<Db>,
    /// In-memory entry-metadata cache keyed by `Db::catalog_generation` (H-2); invalidated
    /// on every catalog write.
    meta_cache: EntryMetaCache,
    /// Generation-keyed alias map (`resolve_alias`, D268).
    aliases_cache: AliasCache,
    /// Generation-keyed fallback-chain cache (`chain`, D268).
    chains_cache: ChainCache,
    /// Generation-keyed `/v1/models` listing cache (`public_models`, D268).
    public_models_cache: PublicModelsCache,
}

impl Catalog {
    pub fn new(db: Arc<Db>) -> Self {
        Self {
            db,
            meta_cache: Arc::new(Mutex::new(None)),
            aliases_cache: Arc::new(Mutex::new(None)),
            chains_cache: Arc::new(Mutex::new(None)),
            public_models_cache: Arc::new(Mutex::new(None)),
        }
    }

    /// Entry metadata (`mcp_name`, `local_name`, `description`, `tags`) for every catalog
    /// entry, cached in memory per catalog generation (H-2): repeated chat requests do not
    /// re-read or re-parse all entry rows when the catalog has not changed.
    pub fn entry_meta(&self) -> Result<Arc<Vec<atomic_router_store::EntryMeta>>, RouterError> {
        let generation = self.db.catalog_generation();
        {
            let cache = self
                .meta_cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some((cached_generation, entries)) = cache.as_ref()
                && *cached_generation == generation
            {
                return Ok(entries.clone());
            }
        }
        let entries = Arc::new(self.db.list_entry_meta().map_err(internal)?);
        let mut cache = self
            .meta_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *cache = Some((generation, entries.clone()));
        Ok(entries)
    }

    pub fn db(&self) -> &Arc<Db> {
        &self.db
    }

    fn aliases_map(&self) -> Result<Arc<std::collections::HashMap<String, String>>, RouterError> {
        let generation = self.db.catalog_generation();
        {
            let cache = self
                .aliases_cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some((cached_generation, aliases)) = cache.as_ref()
                && *cached_generation == generation
            {
                return Ok(aliases.clone());
            }
        }
        let aliases: std::collections::HashMap<String, String> = self
            .db
            .list_aliases()
            .map_err(internal)?
            .into_iter()
            .map(|row| (row.alias, row.target))
            .collect();
        let aliases = Arc::new(aliases);
        let mut cache = self
            .aliases_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *cache = Some((generation, aliases.clone()));
        Ok(aliases)
    }

    /// Applies the single-step alias map to a client model name (D72), served from the
    /// generation-keyed alias cache (D268).
    pub fn resolve_alias(&self, name: &str) -> Result<String, RouterError> {
        Ok(self
            .aliases_map()?
            .get(name)
            .cloned()
            .unwrap_or_else(|| name.to_string()))
    }

    /// Fallback-chain targets for `(surface, canonical name)`: ordered by `sort_price`,
    /// ties `plugin_id`, then `declared_name` (D91).
    pub fn chain(
        &self,
        surface: Surface,
        canonical: &str,
    ) -> Result<Vec<ChainTarget>, RouterError> {
        let generation = self.db.catalog_generation();
        let key = (surface, canonical.to_string());
        {
            let cache = self
                .chains_cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some((cached_generation, chains)) = cache.as_ref()
                && *cached_generation == generation
                && let Some(targets) = chains.get(&key)
            {
                return Ok((**targets).clone());
            }
        }
        let rows = self
            .db
            .chain_targets(surface, canonical)
            .map_err(internal)?;
        let targets: Arc<Vec<ChainTarget>> = Arc::new(
            rows.into_iter()
                .map(|row| ChainTarget {
                    plugin_id: row.plugin_id,
                    plugin_key: row.plugin_key,
                    surface: row.surface,
                    declared_name: row.declared_name,
                    sort_price: row.sort_price,
                    timeout_ms: row.timeout_ms,
                })
                .collect(),
        );
        let mut cache = self
            .chains_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let stale = match cache.as_ref() {
            Some((cached_generation, _)) => *cached_generation != generation,
            None => true,
        };
        if stale {
            *cache = Some((generation, std::collections::HashMap::new()));
        }
        if let Some((_, chains)) = cache.as_mut() {
            chains.insert(key, targets.clone());
        }
        Ok((*targets).clone())
    }

    /// Distinct canonical names of standardized-surface models, sorted ascending
    /// (derived from the generation-keyed `public_models` cache, D268).
    pub fn canonical_models(&self) -> Result<Vec<String>, RouterError> {
        let models = self.public_models_cached()?;
        let mut names: Vec<String> = Vec::new();
        for model in models.iter() {
            if names.last().map(String::as_str) != Some(model.name.as_str()) {
                names.push(model.name.clone());
            }
        }
        Ok(names)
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
        Ok((*self.public_models_cached()?).clone())
    }

    /// Generation-keyed standardized-surface model listing cache (D268).
    pub fn public_models_cached(&self) -> Result<Arc<Vec<PublicModel>>, RouterError> {
        let generation = self.db.catalog_generation();
        {
            let cache = self
                .public_models_cache
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some((cached_generation, models)) = cache.as_ref()
                && *cached_generation == generation
            {
                return Ok(models.clone());
            }
        }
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
        let rows = Arc::new(rows);
        let mut cache = self
            .public_models_cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *cache = Some((generation, rows.clone()));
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
        let timeout_ms = self
            .db
            .entry_timeout_ms(&entry.plugin_key, entry.kind, &entry.local_name)
            .map_err(internal)?;
        Ok(Some(ToolEntry {
            plugin_id: plugin.id,
            plugin_key: entry.plugin_key,
            kind: entry.kind,
            local_name: entry.local_name,
            mcp_name: entry.mcp_name,
            input_schema: entry.input_schema,
            price: entry.price,
            timeout_ms,
        }))
    }

    /// Resolves an opaque entry (tool or media) by its registered MCP name.
    pub fn tool_entry_by_mcp_name(&self, mcp_name: &str) -> Result<Option<ToolEntry>, RouterError> {
        let Some(entry) = self.db.get_entry_by_mcp_name(mcp_name).map_err(internal)? else {
            return Ok(None);
        };
        self.tool_entry_from_row(entry)
    }

    /// A resolvable example name for an entry (D201): provider-qualified
    /// `<short>:<local_name>` when the plugin short name is unique among installed plugins,
    /// else the registered `mcp_name` (which always resolves exactly).
    fn resolvable_example(
        &self,
        entry: &atomic_router_store::rows::EntryRow,
    ) -> Result<String, RouterError> {
        let Some(short) = naming::short_plugin_name(&entry.plugin_key) else {
            return Ok(entry.mcp_name.clone());
        };
        let plugins = self.db.list_plugins().map_err(internal)?;
        let same_short = plugins
            .iter()
            .filter(|plugin| {
                naming::short_plugin_name(&plugin.plugin_key)
                    .is_some_and(|name| name.eq_ignore_ascii_case(&short))
            })
            .count();
        if same_short == 1 {
            Ok(format!("{short}:{}", entry.local_name))
        } else {
            Ok(entry.mcp_name.clone())
        }
    }

    /// A resolvable provider-qualified example for a media entry (the cheapest priced
    /// media entry first), or `None` when no media entry is registered (D201).
    pub fn media_example(&self) -> Result<Option<String>, RouterError> {
        let entries = self.db.list_entries().map_err(internal)?;
        let mut media: Vec<&atomic_router_store::rows::EntryRow> = entries
            .iter()
            .filter(|entry| entry.kind == EntryKind::Media)
            .collect();
        media.sort_by(|a, b| compare_rank(a, b));
        match media.first() {
            Some(entry) => Ok(Some(self.resolvable_example(entry)?)),
            None => Ok(None),
        }
    }

    /// Resolves a requested tool name (D137, D201): exact registered `mcp_name`, a
    /// normalized registered name, a provider-qualified `<short>:<local_name>` or
    /// `<plugin_key>:<local_name>` form, else the declared plugin-local `manifest.name`
    /// when exactly one entry has it. Ambiguous local names return every candidate
    /// registered name (priced/curated first) plus a resolvable example; a miss returns
    /// the closest registered names for "did you mean" errors.
    pub fn resolve_tool(&self, name: &str) -> Result<ToolResolution, RouterError> {
        // Exact registered-name fast path (indexed); the full catalog scan is only needed
        // for a qualified name, declared short name or miss.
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
        // Provider-qualified form: `fal:image_generate` (short plugin name) or
        // `<plugin_key>:<local_name>`.
        if let Some((prefix, local)) = name.split_once(':') {
            let wanted_local = naming::normalize_mcp_name(local);
            let qualified = entries.iter().find(|entry| {
                let short_matches = naming::short_plugin_name(&entry.plugin_key)
                    .is_some_and(|short| short.eq_ignore_ascii_case(prefix));
                let key_matches = entry.plugin_key == prefix;
                (short_matches || key_matches)
                    && naming::normalize_mcp_name(&entry.local_name) == wanted_local
            });
            if let Some(entry) = qualified {
                return Ok(match self.tool_entry_from_row(entry.clone())? {
                    Some(entry) => ToolResolution::Found(entry),
                    None => ToolResolution::NotFound(Vec::new()),
                });
            }
        }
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
                let mut sorted: Vec<&atomic_router_store::rows::EntryRow> = many.to_vec();
                sorted.sort_by(|a, b| compare_rank(a, b));
                let candidates: Vec<String> =
                    sorted.iter().map(|entry| entry.mcp_name.clone()).collect();
                let example = self.resolvable_example(sorted[0])?;
                Ok(ToolResolution::Ambiguous {
                    candidates,
                    example,
                })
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

#[cfg(test)]
mod tests {
    use super::*;
    use atomic_router_shared::price::Price;
    use atomic_router_shared::surface::{PluginSource, PluginStatus, PriceSource};
    use atomic_router_store::rows::{EntryRow, PluginRow};

    fn entry(index: usize) -> EntryRow {
        let price = Price {
            currency: "USD".to_string(),
            rules: vec![],
        };
        EntryRow {
            plugin_key: "local:cache".to_string(),
            kind: EntryKind::Tool,
            local_name: format!("tool{index}"),
            mcp_name: format!("local_cache_tool{index}"),
            description: format!("tool {index}"),
            input_schema: serde_json::json!({"type": "object"}),
            output_schema: None,
            tags: vec![],
            plugin_price: price.clone(),
            price,
            price_source: PriceSource::Plugin,
            sort_price: atomic_router_shared::price::SORT_PRICE_NONE,
            refreshed_at: 1,
        }
    }

    #[test]
    fn entry_meta_cache_is_invalidated_by_catalog_writes() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Arc::new(Db::open(&dir.path().join("router.sqlite3")).expect("open"));
        db.insert_plugin(&PluginRow {
            id: "local:cache".to_string(),
            plugin_key: "local:cache".to_string(),
            slug: "local_cache".to_string(),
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
        })
        .unwrap();
        db.replace_entries("local:cache", &[entry(1), entry(2)])
            .unwrap();
        let catalog = Catalog::new(db.clone());
        let first = catalog.entry_meta().unwrap();
        assert_eq!(first.len(), 2);
        let cached = catalog.entry_meta().unwrap();
        assert!(
            Arc::ptr_eq(&first, &cached),
            "cache hit returns the same Arc"
        );
        db.replace_entries("local:cache", &[entry(3)]).unwrap();
        let updated = catalog.entry_meta().unwrap();
        assert_eq!(updated.len(), 1);
        assert_eq!(updated[0].mcp_name, "local_cache_tool3");
    }
}
