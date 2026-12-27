//! Schema compaction, entry naming and hashing for the aimlapi full catalog (D291, D293).
//!
//! Every per-model media entry and per-tool entry carries its own compacted request /
//! input schema. Compaction keeps an allowlist of JSON-Schema keywords, strips the pinned
//! target field (`model`) at every object level, truncates descriptions to 160 scalar
//! values and falls back through three stages before the generic object schema
//! (`{\"type\":\"object\",\"additionalProperties\":true}` + `schema_unavailable`).

use std::fmt::Write as _;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

pub(crate) const MAX_SCHEMA_BYTES: usize = 16 * 1024;
pub(crate) const MAX_DESCRIPTION_CHARS: usize = 160;

/// Lowercase hex of the SHA-256 digest of `data` (D291 naming fallback).
pub(crate) fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// Truncates to `max` Unicode scalar values without an ellipsis (D293).
pub(crate) fn truncate_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    text.chars().take(max).collect()
}

/// Media slug (D291): lowercase; keep `[a-z0-9.-]`; any other char → `_`; collapse `_`
/// runs; trim leading/trailing `_`.
pub(crate) fn slug_media(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut last_underscore = false;
    for ch in input.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_lowercase() || lower.is_ascii_digit() || lower == '.' || lower == '-' {
            out.push(lower);
            last_underscore = false;
        } else if !last_underscore {
            out.push('_');
            last_underscore = true;
        }
    }
    out.trim_matches('_').to_string()
}

/// Agent Tools slug (D291, frozen): lowercase, non-alphanumerics collapsed to `_`.
pub(crate) fn slug_tool(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut last_underscore = false;
    for ch in input.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            out.push(lower);
            last_underscore = false;
        } else if !last_underscore {
            out.push('_');
            last_underscore = true;
        }
    }
    out.trim_matches('_').to_string()
}

/// The MCP-name normalization the host applies (`crates/shared/src/naming.rs`):
/// lowercase; `[a-z0-9_-]` kept, everything else (including `.`) → `_`.
pub(crate) fn normalized_mcp_chars(name: &str) -> String {
    name.chars()
        .map(|ch| {
            let lower = ch.to_ascii_lowercase();
            if lower.is_ascii_lowercase() || lower.is_ascii_digit() || lower == '_' || lower == '-'
            {
                lower
            } else {
                '_'
            }
        })
        .collect()
}

/// The generic object schema used when a provider schema is missing or exceeds the cap.
pub(crate) fn generic_schema(pinned: &str) -> String {
    let description = truncate_chars(
        &format!(
            "Schema unavailable for {pinned}; pass the request fields documented for this upstream id."
        ),
        MAX_DESCRIPTION_CHARS,
    );
    json!({
        "type": "object",
        "additionalProperties": true,
        "description": description,
    })
    .to_string()
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct CompactOptions {
    /// Remove `properties.model` and `model` from `required` at every object level.
    pub(crate) strip_model: bool,
    /// Adapt image-editing file-object fields (`image`/`mask`/`markup`) to URL/data-URI
    /// strings (or arrays for `image`) per D295.
    pub(crate) adapt_image_edit: bool,
}

fn is_file_schema(node: &Value) -> bool {
    if let Some(object) = node.as_object() {
        if let Some(properties) = object.get("properties").and_then(Value::as_object)
            && ["mimetype", "originalname", "encoding", "fieldname"]
                .iter()
                .any(|key| properties.contains_key(*key))
        {
            return true;
        }
        for key in ["anyOf", "oneOf", "allOf"] {
            if let Some(branches) = object.get(key).and_then(Value::as_array)
                && branches.iter().any(is_file_schema)
            {
                return true;
            }
        }
        if let Some(items) = object.get("items")
            && is_file_schema(items)
        {
            return true;
        }
    }
    false
}

fn edit_string_schema(key: &str, original: &Value, stage: u8) -> Value {
    let mut out = Map::new();
    if key == "image" {
        let mut array_branch = Map::new();
        array_branch.insert("type".to_string(), json!("array"));
        array_branch.insert(
            "items".to_string(),
            json!({"type": "string", "description": "Image URL or data URI (base64)."}),
        );
        if let Some(details) = original.get("anyOf").and_then(Value::as_array) {
            for branch in details {
                if branch.get("type").and_then(Value::as_str) == Some("array") {
                    for key in ["minItems", "maxItems"] {
                        if let Some(value) = branch.get(key) {
                            array_branch.insert(key.to_string(), value.clone());
                        }
                    }
                }
            }
        }
        out.insert(
            "anyOf".to_string(),
            json!([
                {"type": "string", "description": "Image URL or data URI (base64) for one image."},
                Value::Object(array_branch),
            ]),
        );
    } else {
        out.insert("type".to_string(), json!("string"));
    }
    if stage == 1
        && let Some(description) = original.get("description").and_then(Value::as_str)
    {
        out.insert(
            "description".to_string(),
            json!(truncate_chars(description, MAX_DESCRIPTION_CHARS)),
        );
    }
    Value::Object(out)
}

const STAGE3_DROPPED: &[&str] = &[
    "default",
    "format",
    "pattern",
    "minLength",
    "maxLength",
    "minItems",
    "maxItems",
    "minimum",
    "maximum",
];

fn compact_node(node: &Value, opts: CompactOptions, stage: u8) -> Value {
    let Some(object) = node.as_object() else {
        return node.clone();
    };
    let mut out = Map::new();
    for (key, value) in object {
        match key.as_str() {
            "description" => {
                if stage == 1
                    && let Some(text) = value.as_str()
                {
                    out.insert(
                        "description".to_string(),
                        json!(truncate_chars(text, MAX_DESCRIPTION_CHARS)),
                    );
                }
            }
            "properties" => {
                if let Some(properties) = value.as_object() {
                    let mut mapped = Map::new();
                    for (name, property) in properties {
                        if opts.strip_model && name == "model" {
                            continue;
                        }
                        if opts.adapt_image_edit
                            && matches!(name.as_str(), "image" | "mask" | "markup")
                            && is_file_schema(property)
                        {
                            mapped.insert(name.clone(), edit_string_schema(name, property, stage));
                        } else {
                            mapped.insert(name.clone(), compact_node(property, opts, stage));
                        }
                    }
                    out.insert("properties".to_string(), Value::Object(mapped));
                }
            }
            "required" => {
                if let Some(items) = value.as_array() {
                    let filtered: Vec<Value> = items
                        .iter()
                        .filter(|item| {
                            if opts.strip_model && item.as_str() == Some("model") {
                                false
                            } else {
                                item.is_string()
                            }
                        })
                        .cloned()
                        .collect();
                    out.insert("required".to_string(), Value::Array(filtered));
                }
            }
            "anyOf" | "oneOf" | "allOf" => {
                if let Some(branches) = value.as_array() {
                    out.insert(
                        key.clone(),
                        Value::Array(
                            branches
                                .iter()
                                .map(|branch| compact_node(branch, opts, stage))
                                .collect(),
                        ),
                    );
                }
            }
            "items" => match value {
                Value::Array(items) => {
                    out.insert(
                        "items".to_string(),
                        Value::Array(
                            items
                                .iter()
                                .map(|item| compact_node(item, opts, stage))
                                .collect(),
                        ),
                    );
                }
                Value::Object(_) => {
                    out.insert("items".to_string(), compact_node(value, opts, stage));
                }
                _ => {
                    out.insert("items".to_string(), value.clone());
                }
            },
            "additionalProperties" => match value {
                Value::Object(_) => {
                    out.insert(
                        "additionalProperties".to_string(),
                        compact_node(value, opts, stage),
                    );
                }
                Value::Bool(_) => {
                    out.insert("additionalProperties".to_string(), value.clone());
                }
                _ => {}
            },
            "type" | "enum" | "const" | "nullable" => {
                out.insert(key.clone(), value.clone());
            }
            other if STAGE3_DROPPED.contains(&other) && stage < 3 => {
                out.insert(key.clone(), value.clone());
            }
            _ => {}
        }
    }
    Value::Object(out)
}

/// Applies the D293 compaction ladder to a schema source; returns `(schema_json,
/// unavailable)`. Stage 1 keeps descriptions ≤160, stage 2 drops descriptions, stage 3
/// also drops default/format/pattern/min*/max*, stage 4 is the generic object schema.
pub(crate) fn finalize_schema(
    source: &Value,
    opts: CompactOptions,
    pinned: &str,
) -> (String, bool) {
    for stage in 1..=3u8 {
        let value = compact_node(source, opts, stage);
        if !value.is_object() {
            continue;
        }
        if let Ok(text) = serde_json::to_string(&value)
            && text.len() <= MAX_SCHEMA_BYTES
        {
            return (text, false);
        }
    }
    (generic_schema(pinned), true)
}

/// Compacts an output schema (curated aimlapi tools only, D293). Returns `None` when the
/// source is not an object.
pub(crate) fn compact_output_schema(source: &Value) -> Option<String> {
    if !source.is_object() {
        return None;
    }
    let opts = CompactOptions::default();
    for stage in 1..=3u8 {
        let value = compact_node(source, opts, stage);
        if let Ok(text) = serde_json::to_string(&value) {
            return Some(text);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_preserve_dots_and_dashes_and_normalize() {
        assert_eq!(
            slug_media("google/gemini-3.1-flash-lite-image"),
            "google_gemini-3.1-flash-lite-image"
        );
        assert_eq!(
            slug_media("google/gemini-3-1-flash-lite-image"),
            "google_gemini-3-1-flash-lite-image"
        );
        assert_ne!(
            slug_media("google/gemini-3.1-flash-lite-image"),
            slug_media("google/gemini-3-1-flash-lite-image")
        );
        assert_eq!(slug_media("///A//B  C__"), "a_b_c");
        assert_eq!(
            slug_tool("accuweather/list-cities"),
            "accuweather_list_cities"
        );
        assert_eq!(slug_tool("a-b/c.d"), "a_b_c_d");
        assert_eq!(normalized_mcp_chars("gemini-3.1-flash"), "gemini-3_1-flash");
        assert_eq!(sha256_hex(b"abc").len(), 64);
        assert_eq!(truncate_chars("ééé", 2), "éé");
    }

    #[test]
    fn compaction_strips_model_keeps_root_anyof_and_allowlists() {
        let source = json!({
            "type": "object",
            "title": "Dropped",
            "properties": {
                "model": {"type": "string", "enum": ["x/y"]},
                "prompt": {"type": "string", "description": "a".repeat(300), "example": "e"},
                "image_size": {"anyOf": [
                    {"type": "object", "properties": {"width": {"type": "integer", "minimum": 64}}},
                    {"type": "string", "enum": ["square"]}
                ]}
            },
            "required": ["model", "prompt"],
            "additionalProperties": false
        });
        let (text, unavailable) = finalize_schema(
            &source,
            CompactOptions {
                strip_model: true,
                adapt_image_edit: false,
            },
            "x/y",
        );
        assert!(!unavailable);
        let value: Value = serde_json::from_str(&text).expect("json");
        assert!(value["properties"].get("model").is_none());
        assert_eq!(value["required"], json!(["prompt"]));
        assert!(value.get("title").is_none());
        assert!(value["properties"]["prompt"].get("example").is_none());
        assert_eq!(
            value["properties"]["prompt"]["description"]
                .as_str()
                .unwrap()
                .chars()
                .count(),
            160
        );
        assert!(value["properties"]["image_size"]["anyOf"].is_array());
        assert!(text.len() <= MAX_SCHEMA_BYTES);

        let root_anyof = json!({
            "anyOf": [
                {"type": "object", "properties": {"model": {"type": "string"}, "prompt": {"type": "string"}}, "required": ["model", "prompt"]},
                {"type": "object", "properties": {"model": {"type": "string"}, "image_url": {"type": "string"}}, "required": ["model", "image_url"]}
            ]
        });
        let (text, _) = finalize_schema(
            &root_anyof,
            CompactOptions {
                strip_model: true,
                adapt_image_edit: false,
            },
            "v/m",
        );
        let value: Value = serde_json::from_str(&text).expect("json");
        assert_eq!(value["anyOf"].as_array().unwrap().len(), 2);
        for branch in value["anyOf"].as_array().unwrap() {
            assert!(branch["properties"].get("model").is_none());
            assert!(
                !branch["required"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|item| item == "model")
            );
        }
    }

    #[test]
    fn compaction_ladder_drops_descriptions_then_keywords_then_generic() {
        let opts = CompactOptions::default();
        // Stage 1 fits: keep description.
        let small =
            json!({"type": "object", "properties": {"q": {"type": "string", "description": "d"}}});
        let (text, unavailable) = finalize_schema(&small, opts, "p");
        assert!(!unavailable);
        assert!(text.contains("description"));

        // Stage 2: huge descriptions exceed the cap → descriptions dropped.
        let mut props = Map::new();
        for i in 0..80 {
            props.insert(
                format!("field_{i}"),
                json!({"type": "string", "description": "x".repeat(160)}),
            );
        }
        let big_desc = json!({"type": "object", "properties": props});
        let (text, unavailable) = finalize_schema(&big_desc, opts, "p");
        assert!(!unavailable);
        assert!(text.len() <= MAX_SCHEMA_BYTES);
        assert!(!text.contains("description"));

        // Stage 3: still too big with descriptions gone if defaults/enums stay → drop keywords.
        let mut props = Map::new();
        for i in 0..200 {
            props.insert(
                format!("field_{i}"),
                json!({"type": "string", "default": "d".repeat(80), "pattern": "p".repeat(80)}),
            );
        }
        let big_defaults = json!({"type": "object", "properties": props});
        let (text, unavailable) = finalize_schema(&big_defaults, opts, "p");
        assert!(!unavailable);
        assert!(text.len() <= MAX_SCHEMA_BYTES);
        assert!(!text.contains("default"));
        assert!(!text.contains("pattern"));

        // Stage 4: too many properties for any ladder stage → generic + unavailable.
        let mut props = Map::new();
        for i in 0..400 {
            props.insert(
                format!("field_{i}"),
                json!({"type": "string", "enum": ["a".repeat(40), "b".repeat(40)]}),
            );
        }
        let huge = json!({"type": "object", "properties": props});
        let (text, unavailable) = finalize_schema(&huge, opts, "pinned/model");
        assert!(unavailable);
        assert_eq!(text, generic_schema("pinned/model"));
        let value: Value = serde_json::from_str(&text).expect("json");
        assert_eq!(value["type"], "object");
        assert_eq!(value["additionalProperties"], true);
        assert!(text.len() <= MAX_SCHEMA_BYTES);
    }

    #[test]
    fn image_edit_file_fields_adapt_to_url_or_data_uri_strings() {
        let source = json!({
            "type": "object",
            "properties": {
                "model": {"type": "string"},
                "prompt": {"type": "string"},
                "image": {"anyOf": [
                    {"type": "object", "properties": {"mimetype": {"type": "string"}, "originalname": {"type": "string"}, "encoding": {"type": "string"}, "fieldname": {"type": "string"}}, "required": ["mimetype", "originalname", "encoding", "fieldname"]},
                    {"type": "array", "items": {"type": "object", "properties": {"mimetype": {"type": "string"}, "originalname": {"type": "string"}, "encoding": {"type": "string"}, "fieldname": {"type": "string"}}}, "minItems": 1, "maxItems": 5}
                ], "description": "images"},
                "mask": {"type": "object", "properties": {"mimetype": {"type": "string"}, "originalname": {"type": "string"}}, "description": "mask"},
                "markup": {"type": "object", "properties": {"fieldname": {"type": "string"}}}
            },
            "required": ["model", "prompt", "image"]
        });
        let (text, unavailable) = finalize_schema(
            &source,
            CompactOptions {
                strip_model: true,
                adapt_image_edit: true,
            },
            "x/y",
        );
        assert!(!unavailable);
        let value: Value = serde_json::from_str(&text).expect("json");
        assert!(value["properties"].get("model").is_none());
        let image = &value["properties"]["image"];
        assert_eq!(image["anyOf"][0]["type"], "string");
        assert_eq!(image["anyOf"][1]["type"], "array");
        assert_eq!(image["anyOf"][1]["maxItems"], 5);
        assert_eq!(value["properties"]["mask"]["type"], "string");
        assert_eq!(value["properties"]["markup"]["type"], "string");
        assert!(value["properties"]["mask"].get("properties").is_none());
    }
}
