//! Catalog tool merge into chat `tools` (D88), tool-call collection/injection and
//! normalized conversation helpers for the tool-resolution loop (D61, D90).

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::str::FromStr;

use serde_json::{Map, Value, json};

/// One catalog entry offered to the model (built by `ingress` from catalog rows).
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogTool {
    pub mcp_name: String,
    pub local_name: String,
    pub description: String,
    pub input_schema: Value,
    pub tags: Vec<String>,
}

/// The `[tools] merge` mode (D140, D88): `all` merges every catalog entry, `matching`
/// only entries whose name or tags match request words, `off` adds none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogToolMode {
    All,
    Matching,
    Off,
}

impl CatalogToolMode {
    pub const ALL: [CatalogToolMode; 3] = [
        CatalogToolMode::All,
        CatalogToolMode::Matching,
        CatalogToolMode::Off,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            CatalogToolMode::All => "all",
            CatalogToolMode::Matching => "matching",
            CatalogToolMode::Off => "off",
        }
    }
}

impl fmt::Display for CatalogToolMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CatalogToolMode {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .iter()
            .copied()
            .find(|mode| mode.as_str() == value)
            .ok_or_else(|| format!("unknown tools merge mode: {value:?}"))
    }
}

fn words(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

/// The meaningful request words for `matching` (D140, D205): 3+ character words that are
/// not English stopwords, so ordinary agent prompts ("reply with exactly …", "say hi")
/// match nothing unless a real catalog name/tag word is present.
fn request_words(request_text: &str) -> HashSet<String> {
    words(request_text)
        .into_iter()
        .filter(|word| word.len() >= 3 && !atomic_router_shared::text::is_stopword(word))
        .collect()
}

/// `matching` rule (D140, D205): an entry matches when one of its whole keywords — a word
/// of any tag or of its plugin-local manifest name, at least 2 characters and not a
/// stopword — equals a meaningful word of the client request text (case-insensitive) or
/// that word plus a simple plural `s`. Whole-word comparison only: substrings of other
/// words never match.
pub fn tool_matches_request(tool: &CatalogTool, request_text: &str) -> bool {
    fields_match_request(&tool.local_name, &tool.tags, request_text)
}

/// Borrowed view of one catalog entry for tool-merge selection (D268): no `String`
/// clones per request.
#[derive(Debug, Clone, Copy)]
pub struct CatalogToolRef<'a> {
    pub mcp_name: &'a str,
    pub local_name: &'a str,
    pub description: &'a str,
    pub tags: &'a [String],
}

impl<'a> CatalogToolRef<'a> {
    pub fn matches(&self, request_text: &str) -> bool {
        fields_match_request(self.local_name, self.tags, request_text)
    }
}

fn fields_match_request(local_name: &str, tags: &[String], request_text: &str) -> bool {
    let request_words = request_words(request_text);
    if request_words.is_empty() {
        return false;
    }
    let keywords = tags
        .iter()
        .flat_map(|tag| words(tag).into_iter().collect::<Vec<_>>())
        .chain(words(local_name))
        .filter(|keyword| keyword.len() >= 2 && !atomic_router_shared::text::is_stopword(keyword));
    keywords.into_iter().any(|keyword| {
        if request_words.contains(&keyword) {
            return true;
        }
        let plural = format!("{keyword}s");
        request_words.contains(&plural)
    })
}

/// The catalog entries [`merge_catalog_tools_with_mode`] would add, in `mcp_name`
/// ascending order, skipping client-declared tools and capped at `merge_max` (`0` =
/// uncapped). Returned without touching the request so callers can fetch the selected
/// entries' `input_schema` only (H-2).
pub fn select_catalog_tools_for_merge(
    request: &Value,
    catalog: &[CatalogTool],
    mode: CatalogToolMode,
    request_text: &str,
    merge_max: usize,
) -> Vec<CatalogTool> {
    if mode == CatalogToolMode::Off {
        return Vec::new();
    }
    let mut sorted: Vec<&CatalogTool> = catalog
        .iter()
        .filter(|tool| mode == CatalogToolMode::All || tool_matches_request(tool, request_text))
        .collect();
    sorted.sort_by(|a, b| a.mcp_name.cmp(&b.mcp_name));
    let existing: HashSet<String> = request
        .get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|tool| tool.get("name").and_then(Value::as_str))
        .map(str::to_string)
        .collect();
    let mut selected = Vec::new();
    for entry in sorted {
        if merge_max > 0 && selected.len() >= merge_max {
            break;
        }
        if existing.contains(&entry.mcp_name) {
            continue;
        }
        selected.push(entry.clone());
    }
    selected
}

/// Borrowing variant of [`select_catalog_tools_for_merge`] (D268): returns the indices of
/// the selected entries in `mcp_name` ascending order without cloning every entry.
pub fn select_catalog_tool_indices(
    request: &Value,
    catalog: &[CatalogToolRef<'_>],
    mode: CatalogToolMode,
    request_text: &str,
    merge_max: usize,
) -> Vec<usize> {
    if mode == CatalogToolMode::Off {
        return Vec::new();
    }
    let mut sorted: Vec<usize> = catalog
        .iter()
        .enumerate()
        .filter(|(_, tool)| mode == CatalogToolMode::All || tool.matches(request_text))
        .map(|(index, _)| index)
        .collect();
    sorted.sort_by(|left, right| catalog[*left].mcp_name.cmp(catalog[*right].mcp_name));
    let existing: HashSet<&str> = request
        .get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|tool| tool.get("name").and_then(Value::as_str))
        .collect();
    let mut selected = Vec::new();
    for index in sorted {
        if merge_max > 0 && selected.len() >= merge_max {
            break;
        }
        if existing.contains(catalog[index].mcp_name) {
            continue;
        }
        selected.push(index);
    }
    selected
}

/// Appends already-selected catalog tools to `request["tools"]`; returns the count added.
pub fn apply_catalog_tools(request: &mut Value, selected: &[CatalogTool]) -> usize {
    if selected.is_empty() {
        return 0;
    }
    let mut tools: Vec<Value> = request
        .get("tools")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for entry in selected {
        tools.push(json!({
            "name": entry.mcp_name,
            "description": entry.description,
            "parameters": entry.input_schema,
        }));
    }
    request["tools"] = Value::Array(tools);
    selected.len()
}

/// Merges catalog entries into a normalized chat request's `tools` under `mode` (D88,
/// D140, D147): every selected entry whose `mcp_name` is not already among the
/// client-declared tools, in `mcp_name` ascending order, capped at `merge_max` merged
/// entries (`0` = uncapped), as `{name, description, parameters}`; the client's own tools
/// are never altered; returns the number of catalog entries added.
pub fn merge_catalog_tools_with_mode(
    request: &mut Value,
    catalog: &[CatalogTool],
    mode: CatalogToolMode,
    request_text: &str,
    merge_max: usize,
) -> usize {
    let selected = select_catalog_tools_for_merge(request, catalog, mode, request_text, merge_max);
    apply_catalog_tools(request, &selected)
}

/// Merges every catalog entry into a normalized chat request's `tools` (D88; mode `all`).
pub fn merge_catalog_tools(request: &mut Value, catalog: &[CatalogTool]) {
    merge_catalog_tools_with_mode(request, catalog, CatalogToolMode::All, "", 0);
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

/// One tool call collected from a model round (stream events or a complete response).
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

impl ToolCall {
    /// The normalized `arguments` string: an empty argument list is `"{}"`.
    pub fn normalized_arguments(&self) -> String {
        if self.arguments.trim().is_empty() {
            "{}".to_string()
        } else {
            self.arguments.clone()
        }
    }

    /// The parsed arguments object for the opaque request envelope.
    pub fn arguments_value(&self) -> Value {
        match parse_arguments(&self.normalized_arguments()) {
            Value::Object(map) => Value::Object(map),
            _ => json!({}),
        }
    }
}

/// Accumulates `tool_call_start` / `tool_call_delta` events of one streamed round.
#[derive(Debug, Default)]
pub struct ToolCallCollector {
    calls: BTreeMap<usize, ToolCall>,
}

impl ToolCallCollector {
    pub fn new() -> Self {
        Self::default()
    }

    /// Applies one `chat.event/v1` event when it is a tool-call event.
    pub fn push_event(&mut self, event: &Value) {
        let index = event.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
        match event.get("type").and_then(Value::as_str) {
            Some("tool_call_start") => {
                let call = self.calls.entry(index).or_insert_with(|| ToolCall {
                    id: String::new(),
                    name: String::new(),
                    arguments: String::new(),
                });
                if let Some(id) = event.get("id").and_then(Value::as_str) {
                    call.id = id.to_string();
                }
                if let Some(name) = event.get("name").and_then(Value::as_str) {
                    call.name = name.to_string();
                }
            }
            Some("tool_call_delta") => {
                let call = self.calls.entry(index).or_insert_with(|| ToolCall {
                    id: String::new(),
                    name: String::new(),
                    arguments: String::new(),
                });
                if let Some(delta) = event.get("arguments_delta").and_then(Value::as_str) {
                    call.arguments.push_str(delta);
                }
            }
            _ => {}
        }
    }

    /// The round's calls in index order, with empty arguments normalized to `"{}"`.
    pub fn calls(&self) -> Vec<ToolCall> {
        self.calls
            .values()
            .cloned()
            .map(|mut call| {
                call.arguments = call.normalized_arguments();
                call
            })
            .collect()
    }
}

/// Extracts the `tool_call` blocks of a complete `chat.response/v1`.
pub fn complete_tool_calls(response: &Value) -> Vec<ToolCall> {
    let mut out = Vec::new();
    let blocks = response
        .get("message")
        .and_then(|message| message.get("content"))
        .and_then(Value::as_array);
    for block in blocks.into_iter().flatten() {
        if block.get("type").and_then(Value::as_str) != Some("tool_call") {
            continue;
        }
        let arguments = block
            .get("arguments")
            .and_then(Value::as_str)
            .unwrap_or_default();
        out.push(ToolCall {
            id: block
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            name: block
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            arguments: if arguments.trim().is_empty() {
                "{}".to_string()
            } else {
                arguments.to_string()
            },
        });
    }
    out
}

/// Builds the assistant message appended to the normalized conversation for a streamed
/// resolved round: the round's text (when non-empty) followed by its `tool_call` blocks.
pub fn assistant_message(text: Option<&str>, calls: &[ToolCall]) -> Value {
    let mut content = Vec::new();
    if let Some(text) = text.filter(|text| !text.is_empty()) {
        content.push(json!({"type": "text", "text": text}));
    }
    for call in calls {
        content.push(json!({
            "type": "tool_call",
            "id": call.id,
            "name": call.name,
            "arguments": call.normalized_arguments(),
        }));
    }
    json!({"role": "assistant", "content": content})
}

/// Builds the assistant message from a complete response's normalized content blocks
/// (keeps `text` and `tool_call` blocks, normalizing empty tool arguments to `"{}"`).
pub fn assistant_message_from_content(blocks: &[Value]) -> Value {
    let mut content = Vec::new();
    for block in blocks {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => content.push(json!({
                "type": "text",
                "text": block.get("text").and_then(Value::as_str).unwrap_or_default(),
            })),
            Some("tool_call") => {
                let arguments = block
                    .get("arguments")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                content.push(json!({
                    "type": "tool_call",
                    "id": block.get("id").and_then(Value::as_str).unwrap_or_default(),
                    "name": block.get("name").and_then(Value::as_str).unwrap_or_default(),
                    "arguments": if arguments.trim().is_empty() { "{}" } else { arguments },
                }));
            }
            _ => {}
        }
    }
    json!({"role": "assistant", "content": content})
}

/// Maps opaque response content blocks (MCP shapes, `mimeType`) to normalized
/// `tool_result` content blocks (D105 exception is the opaque boundary itself).
pub fn tool_result_content(blocks: &[Value]) -> Vec<Value> {
    blocks
        .iter()
        .filter_map(|block| match block.get("type").and_then(Value::as_str) {
            Some("text") => Some(json!({
                "type": "text",
                "text": block.get("text").and_then(Value::as_str).unwrap_or_default(),
            })),
            Some("image") => Some(json!({
                "type": "image",
                "mime": block.get("mimeType").and_then(Value::as_str).unwrap_or_default(),
                "data_base64": block.get("data").and_then(Value::as_str).unwrap_or_default(),
            })),
            Some("resource") => block
                .get("text")
                .and_then(Value::as_str)
                .map(|text| json!({"type": "text", "text": text})),
            _ => None,
        })
        .collect()
}

/// The error text of a failed tool result: compact `{"error":{"code","message"}}`.
pub fn opaque_error_text(code: &str, message: &str) -> String {
    json!({"error": {"code": code, "message": message}}).to_string()
}

/// One `tool` message carrying a single `tool_result` block.
pub fn tool_result_message(tool_call_id: &str, content: Vec<Value>, is_error: bool) -> Value {
    json!({
        "role": "tool",
        "content": [{
            "type": "tool_result",
            "tool_call_id": tool_call_id,
            "content": content,
            "is_error": is_error,
        }],
    })
}

/// The full `atomic-router.opaque.request/v1` envelope (D90: schema included).
pub fn opaque_request(arguments: Value) -> Value {
    json!({
        "schema": "atomic-router.opaque.request/v1",
        "arguments": arguments,
    })
}

/// Builds the normalized usage JSON block from token fields and measures.
pub fn usage_json(
    input_tokens: u64,
    output_tokens: u64,
    cached_input_tokens: u64,
    measures: &BTreeMap<String, f64>,
) -> Value {
    let measures: Map<String, Value> = measures
        .iter()
        .map(|(name, quantity)| (name.clone(), json!(quantity)))
        .collect();
    json!({
        "input_tokens": input_tokens,
        "output_tokens": output_tokens,
        "cached_input_tokens": cached_input_tokens,
        "measures": Value::Object(measures),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(name: &str) -> CatalogTool {
        CatalogTool {
            mcp_name: name.to_string(),
            local_name: name.to_string(),
            description: format!("does {name}"),
            input_schema: json!({"type": "object"}),
            tags: vec![name.to_string()],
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
    fn mode_off_adds_no_tools_and_keeps_client_tools() {
        let mut request = json!({
            "tools": [{"name": "client", "description": "mine", "parameters": {"type": "object"}}]
        });
        let added = merge_catalog_tools_with_mode(
            &mut request,
            &[tool("echo")],
            CatalogToolMode::Off,
            "please echo image",
            0,
        );
        assert_eq!(added, 0);
        assert_eq!(request["tools"].as_array().unwrap().len(), 1);
        assert_eq!(request["tools"][0]["name"], "client");
        let mut empty = json!({"schema": "atomic-router.chat.request/v1"});
        merge_catalog_tools_with_mode(&mut empty, &[tool("echo")], CatalogToolMode::Off, "echo", 0);
        assert!(empty.get("tools").is_none());
    }

    #[test]
    fn mode_matching_selects_name_and_tag_words_with_plurals() {
        let catalog = vec![
            CatalogTool {
                mcp_name: "local_fal__image_generate".to_string(),
                local_name: "image_generate".to_string(),
                description: "Generate images".to_string(),
                input_schema: json!({"type": "object"}),
                tags: vec!["image".to_string(), "media".to_string()],
            },
            CatalogTool {
                mcp_name: "local_fal__video_generate".to_string(),
                local_name: "video_generate".to_string(),
                description: "Generate videos".to_string(),
                input_schema: json!({"type": "object"}),
                tags: vec!["video".to_string(), "media".to_string()],
            },
            CatalogTool {
                mcp_name: "local_demo__echo".to_string(),
                local_name: "echo".to_string(),
                description: "Echo".to_string(),
                input_schema: json!({"type": "object"}),
                tags: vec!["echo".to_string(), "test".to_string()],
            },
        ];
        // "Say hi" matches nothing.
        let mut say_hi = json!({"messages": []});
        assert_eq!(
            merge_catalog_tools_with_mode(
                &mut say_hi,
                &catalog,
                CatalogToolMode::Matching,
                "say hi",
                0
            ),
            0
        );
        assert!(say_hi.get("tools").is_none());
        // Plural "images" matches the image tag; "media" would match both, so the request
        // must avoid it here.
        let mut image = json!({"messages": []});
        assert_eq!(
            merge_catalog_tools_with_mode(
                &mut image,
                &catalog,
                CatalogToolMode::Matching,
                "make images of a cat",
                0
            ),
            1
        );
        let names: Vec<&str> = image["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["local_fal__image_generate"]);
        // Local-name word matches ("echo").
        let mut echo = json!({"messages": []});
        assert_eq!(
            merge_catalog_tools_with_mode(
                &mut echo,
                &catalog,
                CatalogToolMode::Matching,
                "echo this back",
                0
            ),
            1
        );
        assert_eq!(echo["tools"][0]["name"], "local_demo__echo");
    }

    #[test]
    fn arguments_round_trip() {
        assert_eq!(parse_arguments("{\"a\":1}"), json!({"a": 1}));
        assert_eq!(parse_arguments(""), json!({}));
        assert_eq!(arguments_string(&json!({"a": 1})), "{\"a\":1}");
    }
    #[test]
    fn collector_accumulates_calls_and_normalizes_empty_arguments() {
        let mut collector = ToolCallCollector::new();
        collector.push_event(&json!({
            "schema": "atomic-router.chat.event/v1", "type": "tool_call_start",
            "index": 1, "id": "call_b", "name": "b"
        }));
        collector.push_event(&json!({
            "schema": "atomic-router.chat.event/v1", "type": "tool_call_delta",
            "index": 1, "arguments_delta": "{\"x\":"
        }));
        collector.push_event(&json!({
            "schema": "atomic-router.chat.event/v1", "type": "tool_call_delta",
            "index": 1, "arguments_delta": "1}"
        }));
        collector.push_event(&json!({
            "schema": "atomic-router.chat.event/v1", "type": "tool_call_start",
            "index": 0, "id": "call_a", "name": "a"
        }));
        collector.push_event(&json!({
            "schema": "atomic-router.chat.event/v1", "type": "text_delta", "text": "x"
        }));
        let calls = collector.calls();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].name, "a");
        assert_eq!(calls[0].arguments, "{}");
        assert_eq!(calls[1].arguments, "{\"x\":1}");
        assert_eq!(calls[1].arguments_value(), json!({"x": 1}));
        assert_eq!(calls[0].arguments_value(), json!({}));
    }

    #[test]
    fn complete_response_tool_calls_and_messages() {
        let response = json!({
            "message": {"role": "assistant", "content": [
                {"type": "text", "text": "checking"},
                {"type": "tool_call", "id": "c1", "name": "echo", "arguments": ""},
                {"type": "image", "mime": "image/png", "data_base64": "AA=="}
            ]}
        });
        let calls = complete_tool_calls(&response);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].id, "c1");
        assert_eq!(calls[0].arguments, "{}");
        let assistant =
            assistant_message_from_content(response["message"]["content"].as_array().unwrap());
        assert_eq!(assistant["content"].as_array().unwrap().len(), 2);
        assert_eq!(assistant["content"][1]["arguments"], "{}");

        let streamed = assistant_message(Some("hi"), &calls);
        assert_eq!(
            streamed["content"][0],
            json!({"type": "text", "text": "hi"})
        );
        assert_eq!(streamed["content"][1]["name"], "echo");
    }

    #[test]
    fn tool_result_content_maps_mcp_blocks_and_error_text() {
        let mapped = tool_result_content(&[
            json!({"type": "text", "text": "ok"}),
            json!({"type": "image", "data": "AA==", "mimeType": "image/png"}),
            json!({"type": "resource", "uri": "file://x", "mimeType": "text/plain", "text": "body"}),
            json!({"type": "resource", "uri": "file://y", "mimeType": "application/pdf"}),
            json!({"type": "unknown"}),
        ]);
        assert_eq!(
            mapped,
            vec![
                json!({"type": "text", "text": "ok"}),
                json!({"type": "image", "mime": "image/png", "data_base64": "AA=="}),
                json!({"type": "text", "text": "body"}),
            ]
        );
        assert_eq!(
            opaque_error_text("timeout", "slow"),
            "{\"error\":{\"code\":\"timeout\",\"message\":\"slow\"}}"
        );
        let message = tool_result_message("c1", mapped, true);
        assert_eq!(message["role"], "tool");
        assert_eq!(message["content"][0]["is_error"], true);
        assert_eq!(
            opaque_request(json!({"a": 1}))["schema"],
            "atomic-router.opaque.request/v1"
        );
    }

    #[test]
    fn merge_max_caps_after_filtering_in_mcp_name_order() {
        let catalog = vec![tool("d"), tool("a"), tool("c"), tool("b")];
        let mut all = json!({"messages": []});
        let added = merge_catalog_tools_with_mode(&mut all, &catalog, CatalogToolMode::All, "", 2);
        assert_eq!(added, 2);
        let names: Vec<&str> = all["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["a", "b"]);

        // merge_max = 0 is uncapped.
        let mut uncapped = json!({"messages": []});
        assert_eq!(
            merge_catalog_tools_with_mode(&mut uncapped, &catalog, CatalogToolMode::All, "", 0),
            4
        );

        // A client-declared same-name tool is skipped before the cap counts merged entries.
        let mut client = json!({
            "tools": [{"name": "a", "description": "client", "parameters": {"type": "object"}}]
        });
        let added =
            merge_catalog_tools_with_mode(&mut client, &catalog, CatalogToolMode::All, "", 2);
        assert_eq!(added, 2);
        let names: Vec<&str> = client["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["a", "b", "c"]);

        // matching + merge_max caps the matched set too (request words need >= 3 chars).
        let named = vec![tool("ddd"), tool("aaa"), tool("ccc"), tool("bbb")];
        let mut matching = json!({"messages": []});
        let added = merge_catalog_tools_with_mode(
            &mut matching,
            &named,
            CatalogToolMode::Matching,
            "aaa bbb ccc ddd",
            3,
        );
        assert_eq!(added, 3);
        let names: Vec<&str> = matching["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["aaa", "bbb", "ccc"]);
    }

    #[test]
    fn matching_ignores_stopwords_and_short_words() {
        let catalog = vec![
            tool("echo"),
            CatalogTool {
                mcp_name: "with".to_string(),
                local_name: "with".to_string(),
                description: "with".to_string(),
                input_schema: json!({"type": "object"}),
                tags: vec!["with".to_string()],
            },
        ];
        // An ordinary agent prompt with only stopwords/short words matches nothing.
        for prompt in [
            "Reply with exactly: hello from router",
            "Say hi in three words",
            "please make this",
        ] {
            let mut request = json!({"messages": []});
            assert_eq!(
                merge_catalog_tools_with_mode(
                    &mut request,
                    &catalog,
                    CatalogToolMode::Matching,
                    prompt,
                    32
                ),
                0,
                "prompt {prompt:?}"
            );
        }
        // Whole-word matches still work, including the simple plural.
        let mut request = json!({"messages": []});
        assert_eq!(
            merge_catalog_tools_with_mode(
                &mut request,
                &catalog,
                CatalogToolMode::Matching,
                "generate an image with echo",
                32
            ),
            1
        );
        let names: Vec<&str> = request["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["echo"]);
    }
}
