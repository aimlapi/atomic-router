//! Dynamic catalog snapshot (`/data/catalog.json`) and entry mapping (D147, D149).
//!
//! The snapshot is plugin-private JSON with a schema version (`version = 1`): the
//! normalized MCP tool list from `tools/list`. `describe()` reads it tolerantly (a
//! missing or malformed file yields no entries, never an error); `sync()` writes it
//! atomically (temp file + rename in `/data`). Each snapshotted tool becomes one `tool`
//! entry named `mail_<tool>`, with `mail_help` ordered first.

use std::path::Path;

use atomic_router_provider_sdk::atomic_router::provider::types::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{ProviderError, provider_error};

pub(crate) const SNAPSHOT_VERSION: u32 = 1;
pub(crate) const SNAPSHOT_FILE: &str = "catalog.json";
pub(crate) const SNAPSHOT_TMP: &str = "catalog.json.tmp";
pub(crate) const ENTRY_PREFIX: &str = "mail_";
pub(crate) const HELP_TOOL: &str = "help";
pub(crate) const FALLBACK_INPUT_SCHEMA: &str = r#"{"type":"object","additionalProperties":true}"#;
const TAGS: &[&str] = &["mail", "email", "atomic-mail"];

/// One MCP tool normalized from `tools/list` (`inputSchema` / `outputSchema` are objects
/// in the snapshot; the fallback input schema is applied when MCP's is not an object).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct ToolRecord {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    pub output_schema: Option<Value>,
}

impl ToolRecord {
    /// Normalizes one raw MCP `tools/list` tool object. Returns `None` when the tool has
    /// no non-empty `name`.
    pub(crate) fn from_mcp(tool: &Value) -> Option<ToolRecord> {
        let name = tool
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())?
            .to_string();
        let description = tool
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let input_schema = match tool.get("inputSchema") {
            Some(schema) if schema.is_object() => schema.clone(),
            _ => serde_json::from_str(FALLBACK_INPUT_SCHEMA)
                .expect("fallback input schema is valid JSON"),
        };
        let output_schema = tool.get("outputSchema").filter(|s| s.is_object()).cloned();
        Some(ToolRecord {
            name,
            description,
            input_schema,
            output_schema,
        })
    }
}

/// The persisted snapshot: schema version + normalized tools.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Snapshot {
    pub version: u32,
    pub tools: Vec<ToolRecord>,
}

impl Default for Snapshot {
    fn default() -> Self {
        Snapshot {
            version: SNAPSHOT_VERSION,
            tools: Vec::new(),
        }
    }
}

/// Reads `/data/catalog.json` tolerantly: missing, malformed or foreign-version snapshot
/// yields the empty catalog.
pub(crate) fn read_snapshot(dir: &Path) -> Snapshot {
    let Ok(bytes) = std::fs::read(dir.join(SNAPSHOT_FILE)) else {
        return Snapshot::default();
    };
    match serde_json::from_slice::<Snapshot>(&bytes) {
        Ok(snapshot) if snapshot.version == SNAPSHOT_VERSION => snapshot,
        _ => Snapshot::default(),
    }
}

/// Writes the snapshot atomically: temp file in the same directory, then rename.
pub(crate) fn write_snapshot(dir: &Path, tools: &[ToolRecord]) -> Result<(), ProviderError> {
    let snapshot = Snapshot {
        version: SNAPSHOT_VERSION,
        tools: tools.to_vec(),
    };
    let bytes = serde_json::to_vec(&snapshot)
        .map_err(|error| provider_error(500, "internal", format!("serialize snapshot: {error}")))?;
    let tmp = dir.join(SNAPSHOT_TMP);
    if let Err(error) = std::fs::write(&tmp, &bytes) {
        return Err(provider_error(
            500,
            "internal",
            format!("write snapshot: {error}"),
        ));
    }
    if let Err(error) = std::fs::rename(&tmp, dir.join(SNAPSHOT_FILE)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(provider_error(
            500,
            "internal",
            format!("rename snapshot: {error}"),
        ));
    }
    Ok(())
}

/// The local entry name for an MCP tool: `mail_<tool>`.
pub(crate) fn entry_name(tool: &str) -> String {
    format!("{ENTRY_PREFIX}{tool}")
}

/// Maps snapshotted tools to descriptor `tool` entries: `mail_help` first, then the
/// remaining tools in snapshot order. Every entry is free per call (`calls` 0.0).
pub(crate) fn snapshot_entries(tools: &[ToolRecord]) -> Vec<Entry> {
    let mut ordered: Vec<&ToolRecord> =
        tools.iter().filter(|tool| tool.name == HELP_TOOL).collect();
    ordered.extend(tools.iter().filter(|tool| tool.name != HELP_TOOL));
    ordered
        .into_iter()
        .map(|tool| Entry {
            kind: EntryKind::Tool,
            manifest: Manifest {
                name: entry_name(&tool.name),
                description: tool.description.clone(),
                input_schema: tool.input_schema.to_string(),
                output_schema: tool.output_schema.as_ref().map(Value::to_string),
                tags: TAGS.iter().map(|tag| (*tag).to_string()).collect(),
                price: Price {
                    currency: "USD".to_string(),
                    rules: vec![PriceRule {
                        measure: "calls".to_string(),
                        rate: 0.0,
                        per: 1.0,
                    }],
                },
                timeout_ms: None,
            },
        })
        .collect()
}

#[cfg(test)]
use serde_json::json;

#[cfg(test)]
pub(crate) fn sample_tools() -> Vec<ToolRecord> {
    vec![
        ToolRecord {
            name: "read_inbox".to_string(),
            description: "List recent messages".to_string(),
            input_schema: json!({"type": "object", "properties": {"limit": {"type": "integer"}}}),
            output_schema: Some(json!({"type": "object"})),
        },
        ToolRecord {
            name: "send_email".to_string(),
            description: "Send an email".to_string(),
            input_schema: json!({"type": "object", "properties": {"to": {"type": "string"}}}),
            output_schema: None,
        },
        ToolRecord {
            name: "help".to_string(),
            description: "Documentation".to_string(),
            input_schema: json!({"type": "object"}),
            output_schema: Some(
                json!({"type": "object", "properties": {"text": {"type": "string"}}}),
            ),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "atomic-router-atomic-mail-{name}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn snapshot_round_trip_is_atomic_and_tolerant() {
        let dir = temp_dir("roundtrip");
        assert_eq!(read_snapshot(&dir), Snapshot::default());
        let tools = sample_tools();
        write_snapshot(&dir, &tools).expect("write");
        assert!(!dir.join(SNAPSHOT_TMP).exists(), "temp file renamed away");
        let snapshot = read_snapshot(&dir);
        assert_eq!(snapshot.version, SNAPSHOT_VERSION);
        assert_eq!(snapshot.tools, tools);
        let stored: Value =
            serde_json::from_slice(&std::fs::read(dir.join(SNAPSHOT_FILE)).expect("read"))
                .expect("json");
        assert_eq!(stored["version"], 1);
        assert_eq!(stored["tools"].as_array().expect("tools").len(), 3);

        // A later write replaces the previous snapshot.
        write_snapshot(&dir, &tools[..1]).expect("replace");
        assert_eq!(read_snapshot(&dir).tools, tools[..1]);

        // Malformed JSON and a foreign schema version both yield the empty catalog.
        std::fs::write(dir.join(SNAPSHOT_FILE), b"{not json").expect("write");
        assert_eq!(read_snapshot(&dir), Snapshot::default());
        std::fs::write(
            dir.join(SNAPSHOT_FILE),
            br#"{"version":99,"tools":[{"name":"x","description":"","input_schema":{},"output_schema":null}]}"#,
        )
        .expect("write");
        assert_eq!(read_snapshot(&dir), Snapshot::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mcp_tool_normalizes_schemas_with_fallback() {
        let tool = ToolRecord::from_mcp(&json!({
            "name": "read_inbox",
            "description": "Read",
            "inputSchema": {"type": "object", "properties": {"limit": {"type": "integer"}}},
            "outputSchema": {"type": "object"}
        }))
        .expect("tool");
        assert_eq!(tool.name, "read_inbox");
        assert_eq!(tool.description, "Read");
        assert!(tool.input_schema.is_object());
        assert_eq!(tool.output_schema, Some(json!({"type": "object"})));

        let fallback = ToolRecord::from_mcp(&json!({
            "name": "no_schema",
            "inputSchema": "not-an-object",
            "outputSchema": ["not", "an", "object"]
        }))
        .expect("tool");
        assert_eq!(
            fallback.input_schema,
            json!({"type": "object", "additionalProperties": true})
        );
        assert_eq!(fallback.output_schema, None);
        assert_eq!(fallback.description, "");

        assert!(ToolRecord::from_mcp(&json!({"description": "no name"})).is_none());
        assert!(ToolRecord::from_mcp(&json!({"name": "  "})).is_none());
    }

    #[test]
    fn entries_are_named_mail_tool_free_and_help_first() {
        let entries = snapshot_entries(&sample_tools());
        let names: Vec<&str> = entries
            .iter()
            .map(|entry| entry.manifest.name.as_str())
            .collect();
        assert_eq!(
            names,
            vec!["mail_help", "mail_read_inbox", "mail_send_email"]
        );
        for entry in &entries {
            assert_eq!(entry.kind, EntryKind::Tool);
            assert_eq!(
                entry.manifest.tags,
                vec![
                    "mail".to_string(),
                    "email".to_string(),
                    "atomic-mail".to_string()
                ]
            );
            assert_eq!(entry.manifest.price.currency, "USD");
            assert_eq!(entry.manifest.price.rules.len(), 1);
            assert_eq!(entry.manifest.price.rules[0].measure, "calls");
            assert_eq!(entry.manifest.price.rules[0].rate, 0.0);
            assert_eq!(entry.manifest.price.rules[0].per, 1.0);
            let schema: Value = serde_json::from_str(&entry.manifest.input_schema).expect("schema");
            assert!(schema.is_object());
        }
        let help = &entries[0].manifest;
        let help_schema: Value =
            serde_json::from_str(help.output_schema.as_deref().expect("help output schema"))
                .expect("schema JSON");
        assert_eq!(
            help_schema,
            serde_json::json!({"type": "object", "properties": {"text": {"type": "string"}}})
        );
        let read = &entries[1].manifest;
        assert_eq!(read.output_schema.as_deref(), Some(r#"{"type":"object"}"#));
        let send = &entries[2].manifest;
        assert_eq!(send.output_schema, None);
    }

    #[test]
    fn empty_tools_yield_no_entries() {
        assert!(snapshot_entries(&[]).is_empty());
    }
}
