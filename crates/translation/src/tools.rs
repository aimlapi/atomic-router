//! Catalog tool merge into chat `tools` (D88) and tool-call helpers.

use std::collections::HashSet;

use serde_json::{Value, json};

/// One catalog entry offered to the model (built by `ingress` from catalog rows).
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogTool {
    pub mcp_name: String,
    pub description: String,
    pub input_schema: Value,
}

/// Merges catalog entries into a normalized chat request's `tools` (D88): every entry
/// whose `mcp_name` is not already among the client-declared tools, in `mcp_name`
/// ascending order, as `{name, description, parameters}`; the client's own tools are
/// never altered; no cap in v1.
pub fn merge_catalog_tools(request: &mut Value, catalog: &[CatalogTool]) {
    let mut sorted: Vec<&CatalogTool> = catalog.iter().collect();
    sorted.sort_by(|a, b| a.mcp_name.cmp(&b.mcp_name));
    let mut tools: Vec<Value> = request
        .get("tools")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let existing: HashSet<String> = tools
        .iter()
        .filter_map(|tool| tool.get("name").and_then(Value::as_str))
        .map(str::to_string)
        .collect();
    for entry in sorted {
        if existing.contains(&entry.mcp_name) {
            continue;
        }
        tools.push(json!({
            "name": entry.mcp_name,
            "description": entry.description,
            "parameters": entry.input_schema,
        }));
    }
    if !tools.is_empty() {
        request["tools"] = Value::Array(tools);
    }
}

/// Serializes a parsed tool-call arguments value back to the normalized string form.
pub fn arguments_string(arguments: &Value) -> String {
    match arguments {
        Value::String(text) => text.clone(),
        other => serde_json::to_string(other).unwrap_or_else(|_| "{}".to_string()),
    }
}

/// Parses a normalized tool-call arguments string into a JSON value (for encoders that
/// carry parsed arguments).
pub fn parse_arguments(arguments: &str) -> Value {
    if arguments.trim().is_empty() {
        return json!({});
    }
    serde_json::from_str(arguments).unwrap_or_else(|_| Value::String(arguments.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(name: &str) -> CatalogTool {
        CatalogTool {
            mcp_name: name.to_string(),
            description: format!("does {name}"),
            input_schema: json!({"type": "object"}),
        }
    }

    #[test]
    fn merges_missing_entries_in_mcp_name_order_without_touching_client_tools() {
        let mut request = json!({
            "schema": "atomic-router.chat.request/v1",
            "tools": [{"name": "zeta", "description": "client zeta", "parameters": {"type": "object"}}]
        });
        merge_catalog_tools(&mut request, &[tool("b"), tool("zeta"), tool("a")]);
        let tools = request["tools"].as_array().unwrap();
        let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, vec!["zeta", "a", "b"]);
        assert_eq!(tools[0]["description"], "client zeta");
        assert_eq!(tools[1]["parameters"], json!({"type": "object"}));
    }

    #[test]
    fn empty_request_gets_catalog_tools() {
        let mut request = json!({"schema": "atomic-router.chat.request/v1"});
        merge_catalog_tools(&mut request, &[tool("only")]);
        assert_eq!(request["tools"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn arguments_round_trip() {
        assert_eq!(parse_arguments("{\"a\":1}"), json!({"a": 1}));
        assert_eq!(parse_arguments(""), json!({}));
        assert_eq!(arguments_string(&json!({"a": 1})), "{\"a\":1}");
    }
}
