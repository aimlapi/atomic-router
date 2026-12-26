//! Pure routing policy: `plan(surface, model_name)` applies the alias map and returns
//! the ordered target chain by `sort_price` (D91, D62, D56). No bytes, wire formats,
//! attempt outcomes or I/O.

use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::surface::Surface;
use serde_json::json;

/// One element of the fallback chain (glossary "Target", D91).
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub plugin_id: String,
    pub plugin_key: String,
    pub surface: Surface,
    pub declared_name: String,
    pub sort_price: f64,
    /// Per-entry `timeout_ms` override (`None` = absent, D248).
    pub timeout_ms: Option<i64>,
}

/// The routing result: the canonical model name after aliases and the ordered chain.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// The canonical model name after the single-step alias map.
    pub canonical_model: String,
    /// Ordered fallback chain (empty never: no target is `unknown_model`).
    pub targets: Vec<Target>,
}

/// The catalog facts routing reads. Implemented by `catalog::Catalog` over the store and
/// by plain in-memory doubles in tests.
pub trait Facts {
    fn resolve_alias(&self, name: &str) -> Result<String, RouterError>;
    fn chain(&self, surface: Surface, canonical: &str) -> Result<Vec<Target>, RouterError>;
}

impl Facts for atomic_router_catalog::Catalog {
    fn resolve_alias(&self, name: &str) -> Result<String, RouterError> {
        atomic_router_catalog::Catalog::resolve_alias(self, name)
    }

    fn chain(&self, surface: Surface, canonical: &str) -> Result<Vec<Target>, RouterError> {
        Ok(
            atomic_router_catalog::Catalog::chain(self, surface, canonical)?
                .into_iter()
                .map(|target| Target {
                    plugin_id: target.plugin_id,
                    plugin_key: target.plugin_key,
                    surface: target.surface,
                    declared_name: target.declared_name,
                    sort_price: target.sort_price,
                    timeout_ms: target.timeout_ms,
                })
                .collect(),
        )
    }
}

/// `plan(surface, model_name)`: alias → canonical name, targets for that surface ordered
/// by `sort_price`, ties `plugin_id` then `declared_name` (D91). No target →
/// `unknown_model` 404 with `details {model, surface}`.
pub fn plan(facts: &dyn Facts, surface: Surface, model_name: &str) -> Result<Plan, RouterError> {
    let canonical_model = facts.resolve_alias(model_name)?;
    let mut targets = facts.chain(surface, &canonical_model)?;
    targets.sort_by(|a, b| {
        a.sort_price
            .total_cmp(&b.sort_price)
            .then_with(|| a.plugin_id.cmp(&b.plugin_id))
            .then_with(|| a.declared_name.cmp(&b.declared_name))
    });
    if targets.is_empty() {
        return Err(RouterError::new(
            ErrorKind::UnknownModel,
            format!(
                "unknown model `{model_name}` for surface {surface}; see /v1/models or call search_tool to list models"
            ),
        )
        .with_details(json!({ "model": model_name, "surface": surface.as_str() })));
    }
    Ok(Plan {
        canonical_model,
        targets,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct FakeFacts {
        aliases: HashMap<String, String>,
        targets: HashMap<(Surface, String), Vec<Target>>,
    }

    impl Facts for FakeFacts {
        fn resolve_alias(&self, name: &str) -> Result<String, RouterError> {
            Ok(self
                .aliases
                .get(name)
                .cloned()
                .unwrap_or_else(|| name.to_string()))
        }

        fn chain(&self, surface: Surface, canonical: &str) -> Result<Vec<Target>, RouterError> {
            Ok(self
                .targets
                .get(&(surface, canonical.to_string()))
                .cloned()
                .unwrap_or_default())
        }
    }

    fn target(plugin: &str, declared: &str, price: f64) -> Target {
        Target {
            plugin_id: format!("local:{plugin}"),
            plugin_key: format!("local:{plugin}"),
            surface: Surface::Chat,
            declared_name: declared.to_string(),
            sort_price: price,
            timeout_ms: None,
        }
    }

    #[test]
    fn orders_by_sort_price_then_plugin_id_then_declared_name() {
        let mut facts = FakeFacts {
            aliases: HashMap::new(),
            targets: HashMap::new(),
        };
        facts.targets.insert(
            (Surface::Chat, "m".to_string()),
            vec![
                target("b", "m", 2.0),
                target("a", "z", 1.0),
                target("a", "a", 1.0),
                target("c", "m", 1e30),
            ],
        );
        let plan = plan(&facts, Surface::Chat, "m").unwrap();
        let order: Vec<(&str, &str)> = plan
            .targets
            .iter()
            .map(|t| (t.plugin_id.as_str(), t.declared_name.as_str()))
            .collect();
        assert_eq!(
            order,
            vec![
                ("local:a", "a"),
                ("local:a", "z"),
                ("local:b", "m"),
                ("local:c", "m")
            ]
        );
        assert_eq!(plan.canonical_model, "m");
    }

    #[test]
    fn alias_maps_to_the_canonical_name() {
        let mut facts = FakeFacts {
            aliases: HashMap::new(),
            targets: HashMap::new(),
        };
        facts
            .aliases
            .insert("fast".to_string(), "real-model".to_string());
        facts.targets.insert(
            (Surface::Chat, "real-model".to_string()),
            vec![target("a", "real-model", 1.0)],
        );
        let plan = plan(&facts, Surface::Chat, "fast").unwrap();
        assert_eq!(plan.canonical_model, "real-model");
        assert_eq!(plan.targets[0].declared_name, "real-model");
    }

    #[test]
    fn wrong_surface_or_unknown_is_unknown_model_with_details() {
        let mut facts = FakeFacts {
            aliases: HashMap::new(),
            targets: HashMap::new(),
        };
        facts.targets.insert(
            (Surface::Chat, "m".to_string()),
            vec![target("a", "m", 1.0)],
        );
        let error = plan(&facts, Surface::Embedding, "m").unwrap_err();
        assert_eq!(error.kind, ErrorKind::UnknownModel);
        assert_eq!(error.status, 404);
        assert_eq!(error.code, "unknown_model");
        assert_eq!(
            error.details,
            Some(json!({ "model": "m", "surface": "embedding" }))
        );
    }
}
