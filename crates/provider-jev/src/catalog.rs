//! Jev model catalog (D150): the static baseline (`jev-1.16.0`, `jev-1.14.0`,
//! `jev-1.13.0`), the `/data/catalog.json` snapshot written by `sync()` from
//! `GET /v1/models`, and the pricing/capability rules shared by every model.

use atomic_router_provider_sdk::atomic_router::provider::types::*;
use serde_json::{Value, json};

pub(crate) const SNAPSHOT_PATH: &str = "/data/catalog.json";
pub(crate) const SNAPSHOT_SCHEMA: &str = "atomic-router.jev.catalog/v1";
pub(crate) const MAX_MODELS: usize = 8192;
const MAX_NAME_CHARS: usize = 128;

/// The documented versioned ids shipped as the keyless static baseline (D150).
pub(crate) const STATIC_BASELINE: [&str; 3] = ["jev-1.16.0", "jev-1.14.0", "jev-1.13.0"];

/// One model returned by `GET /v1/models` (or stored in the snapshot).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LiveModel {
    pub name: String,
    pub description: String,
    pub release_date: String,
}

fn price_rules(rules: &[(&str, f64, f64)]) -> Price {
    Price {
        currency: "USD".to_string(),
        rules: rules
            .iter()
            .map(|(measure, rate, per)| PriceRule {
                measure: (*measure).to_string(),
                rate: *rate,
                per: *per,
            })
            .collect(),
    }
}

/// D150 pricing: $0.042/M input tokens (list; intro 50% off through 2026-12-31 noted in
/// docs), output free; the zero `requests` rule gives decision `sort_price` 0.
fn decision_price() -> Price {
    price_rules(&[
        ("input_tokens", 0.042, 1_000_000.0),
        ("output_tokens", 0.0, 1_000_000.0),
        ("requests", 0.0, 1.0),
    ])
}

/// Vision on `jev-1.16.0`, `jev-1.14.0` and the aliases (`jev-latest`, `jev-preview`);
/// none on `jev-1.13.0` (D150). Versioned ids `jev-<major>.<minor>.*` get vision from
/// minor 14, aliases and unversioned names get it.
pub(crate) fn has_vision(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("jev-") else {
        return true;
    };
    let mut parts = rest.split('.');
    let (Some(major), Some(minor)) = (parts.next(), parts.next()) else {
        return true;
    };
    if !major.chars().all(|c| c.is_ascii_digit()) || !minor.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    let major: u32 = major.parse().unwrap_or(1);
    let minor: u32 = minor.parse().unwrap_or(0);
    major > 1 || (major == 1 && minor >= 14)
}

pub(crate) fn decision_model(name: &str) -> Model {
    Model {
        declared_name: name.to_string(),
        surface: Surface::Decision,
        capabilities: if has_vision(name) {
            vec!["vision".to_string()]
        } else {
            vec![]
        },
        price: decision_price(),
        timeout_ms: None,
    }
}

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.chars().count() <= MAX_NAME_CHARS
}

/// Parses a `GET /v1/models` body `{"models":[{"name","description","release_date"}]}`.
/// Malformed top-level shapes are upstream errors; individual rows without a valid name
/// are skipped. Duplicate names keep the first row and the list is capped at the
/// descriptor model limit (leaving room for the static baseline).
pub(crate) fn parse_models_response(body: &[u8]) -> Result<Vec<LiveModel>, ProviderError> {
    let value: Value = serde_json::from_slice(body).map_err(|error| ProviderError {
        status: 502,
        code: "upstream_error".to_string(),
        message: format!("models response is not JSON: {error}"),
    })?;
    let models = value
        .get("models")
        .and_then(Value::as_array)
        .ok_or_else(|| ProviderError {
            status: 502,
            code: "upstream_error".to_string(),
            message: "models response has no `models` array".to_string(),
        })?;
    let mut out: Vec<LiveModel> = Vec::new();
    let limit = MAX_MODELS - STATIC_BASELINE.len();
    for item in models {
        if out.len() >= limit {
            break;
        }
        let Some(object) = item.as_object() else {
            continue;
        };
        let Some(name) = object.get("name").and_then(Value::as_str) else {
            continue;
        };
        if !valid_name(name) || out.iter().any(|model| model.name == name) {
            continue;
        }
        let text = |key: &str| {
            object
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        out.push(LiveModel {
            name: name.to_string(),
            description: text("description"),
            release_date: text("release_date"),
        });
    }
    Ok(out)
}

/// The `/data/catalog.json` snapshot JSON for the live models.
pub(crate) fn snapshot_json(models: &[LiveModel]) -> Value {
    json!({
        "schema": SNAPSHOT_SCHEMA,
        "models": models
            .iter()
            .map(|model| json!({
                "name": model.name,
                "description": model.description,
                "release_date": model.release_date,
            }))
            .collect::<Vec<_>>(),
    })
}

fn snapshot_names(snapshot: &str) -> Vec<String> {
    let Ok(value) = serde_json::from_str::<Value>(snapshot) else {
        return Vec::new();
    };
    if value.get("schema").and_then(Value::as_str) != Some(SNAPSHOT_SCHEMA) {
        return Vec::new();
    }
    let Some(models) = value.get("models").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for item in models {
        let Some(name) = item.get("name").and_then(Value::as_str) else {
            continue;
        };
        if valid_name(name) && !names.iter().any(|existing| existing == name) {
            names.push(name.to_string());
        }
    }
    names
}

/// The descriptor model list: the static baseline in documented order, followed by the
/// snapshot's live names (deduplicated, sorted) — a missing or malformed snapshot yields
/// the static baseline alone (D147, D150).
pub(crate) fn models_with_snapshot(snapshot: Option<&str>) -> Vec<Model> {
    let mut names: Vec<String> = STATIC_BASELINE.iter().map(|s| (*s).to_string()).collect();
    if let Some(snapshot) = snapshot {
        let mut live: Vec<String> = snapshot_names(snapshot)
            .into_iter()
            .filter(|name| !names.contains(name))
            .collect();
        live.sort();
        for name in live {
            if names.len() >= MAX_MODELS {
                break;
            }
            names.push(name);
        }
    }
    names.iter().map(|name| decision_model(name)).collect()
}

pub(crate) fn load_snapshot_at(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

pub(crate) fn load_snapshot() -> Option<String> {
    load_snapshot_at(SNAPSHOT_PATH)
}

/// Writes the snapshot atomically (temp file + rename) at `path`.
pub(crate) fn write_snapshot_at(path: &str, snapshot: &Value) -> Result<(), ProviderError> {
    let bytes = serde_json::to_vec(snapshot).map_err(|error| ProviderError {
        status: 500,
        code: "internal".to_string(),
        message: format!("serialize catalog snapshot: {error}"),
    })?;
    let tmp = format!("{path}.tmp");
    std::fs::write(&tmp, bytes).map_err(|error| ProviderError {
        status: 500,
        code: "internal".to_string(),
        message: format!("write catalog snapshot: {error}"),
    })?;
    std::fs::rename(&tmp, path).map_err(|error| ProviderError {
        status: 500,
        code: "internal".to_string(),
        message: format!("replace catalog snapshot: {error}"),
    })
}

/// Writes the snapshot atomically (temp file + rename in `/data`).
pub(crate) fn write_snapshot(snapshot: &Value) -> Result<(), ProviderError> {
    write_snapshot_at(SNAPSHOT_PATH, snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_baseline_has_expected_capabilities_and_price() {
        let models = models_with_snapshot(None);
        let names: Vec<&str> = models.iter().map(|m| m.declared_name.as_str()).collect();
        assert_eq!(names, vec!["jev-1.16.0", "jev-1.14.0", "jev-1.13.0"]);
        for model in &models {
            assert_eq!(model.surface, Surface::Decision);
            if model.declared_name == "jev-1.13.0" {
                assert!(model.capabilities.is_empty());
            } else {
                assert_eq!(model.capabilities, vec!["vision".to_string()]);
            }
            let rate = |measure: &str| {
                model
                    .price
                    .rules
                    .iter()
                    .find(|rule| rule.measure == measure)
                    .map(|rule| (rule.rate, rule.per))
                    .unwrap_or_else(|| panic!("missing {measure} rule"))
            };
            assert_eq!(rate("input_tokens"), (0.042, 1_000_000.0));
            assert_eq!(rate("output_tokens"), (0.0, 1_000_000.0));
            assert_eq!(rate("requests"), (0.0, 1.0));
            assert_eq!(model.price.currency, "USD");
        }
    }

    #[test]
    fn parses_models_and_merges_snapshot_with_static_baseline() {
        let live = parse_models_response(
            br#"{"models":[
                {"name":"jev-latest","description":"Latest Jev","release_date":"2026-10-22"},
                {"name":"jev-preview","description":"Preview Jev","release_date":"2026-10-14"},
                {"name":"jev-1.14.0","description":"Duplicate static id"},
                {"name":"","description":"skipped"},
                {"description":"no name"}
            ]}"#,
        )
        .expect("parses");
        let names: Vec<&str> = live.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, vec!["jev-latest", "jev-preview", "jev-1.14.0"]);

        let snapshot = snapshot_json(&live).to_string();
        let models = models_with_snapshot(Some(&snapshot));
        let names: Vec<&str> = models.iter().map(|m| m.declared_name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "jev-1.16.0",
                "jev-1.14.0",
                "jev-1.13.0",
                "jev-latest",
                "jev-preview"
            ]
        );
        let latest = models
            .iter()
            .find(|m| m.declared_name == "jev-latest")
            .expect("alias");
        assert_eq!(latest.capabilities, vec!["vision".to_string()]);
        let preview = models
            .iter()
            .find(|m| m.declared_name == "jev-preview")
            .expect("alias");
        assert_eq!(preview.capabilities, vec!["vision".to_string()]);
        let old = models
            .iter()
            .find(|m| m.declared_name == "jev-1.13.0")
            .expect("1.13");
        assert!(old.capabilities.is_empty());
    }

    #[test]
    fn malformed_snapshot_falls_back_to_static_baseline() {
        for snapshot in [
            "not json",
            r#"{"schema":"wrong/v1","models":[{"name":"jev-latest"}]}"#,
            r#"{"schema":"atomic-router.jev.catalog/v1"}"#,
            r#"{"schema":"atomic-router.jev.catalog/v1","models":"nope"}"#,
        ] {
            let names: Vec<String> = models_with_snapshot(Some(snapshot))
                .into_iter()
                .map(|m| m.declared_name)
                .collect();
            assert_eq!(names, vec!["jev-1.16.0", "jev-1.14.0", "jev-1.13.0"]);
        }
    }

    #[test]
    fn models_response_must_have_models_array() {
        let error = parse_models_response(b"{}").expect_err("missing");
        assert_eq!((error.status, error.code.as_str()), (502, "upstream_error"));
        let error = parse_models_response(b"not json").expect_err("json");
        assert_eq!((error.status, error.code.as_str()), (502, "upstream_error"));
    }

    #[test]
    fn snapshot_write_and_load_round_trip_and_errors() {
        let dir = std::env::temp_dir().join(format!("jev-catalog-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let path = dir.join("catalog.json");
        let path_text = path.to_str().unwrap();
        assert!(load_snapshot_at(path_text).is_none(), "missing snapshot");
        let live = parse_models_response(
            br#"{"models":[{"name":"jev-latest","description":"Latest","release_date":"2026-10-22"}]}"#,
        )
        .expect("parses");
        let snapshot = snapshot_json(&live);
        write_snapshot_at(path_text, &snapshot).expect("write snapshot");
        assert!(
            !path.with_extension("json.tmp").exists(),
            "tmp renamed away"
        );
        let loaded = load_snapshot_at(path_text).expect("snapshot readable");
        let names: Vec<String> = models_with_snapshot(Some(&loaded))
            .into_iter()
            .map(|model| model.declared_name)
            .collect();
        assert!(names.contains(&"jev-latest".to_string()), "{names:?}");
        assert_eq!(names.len(), 4);

        // An unwritable directory path surfaces io_error (not a panic).
        let error = write_snapshot_at(
            dir.join("missing-dir/catalog.json").to_str().unwrap(),
            &snapshot,
        )
        .expect_err("write error");
        assert_eq!(error.status, 500);
        assert_eq!(error.code, "internal");
        assert!(
            error.message.contains("write catalog snapshot"),
            "{}",
            error.message
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn capabilities_follow_version() {
        assert!(has_vision("jev-1.16.0"));
        assert!(has_vision("jev-1.14.0"));
        assert!(!has_vision("jev-1.13.0"));
        assert!(!has_vision("jev-1.12.5"));
        assert!(has_vision("jev-2.0.0"));
        assert!(has_vision("jev-latest"));
        assert!(has_vision("jev-preview"));
    }
}
