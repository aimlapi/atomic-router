//! The closed router error model and its per-listener envelopes (data-shapes §4, D67, D81, D108).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// The complete closed set of router error kinds (data-shapes §4, D81).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    InvalidRequest,
    PayloadTooLarge,
    UnsupportedMediaType,
    Unauthorized,
    UnknownModel,
    NotFound,
    MethodNotAllowed,
    ConfigurationError,
    Conflict,
    InvalidDescriptor,
    InvalidSkill,
    InstallFailed,
    Overloaded,
    RateLimited,
    BudgetExceeded,
    ChainExhausted,
    Timeout,
    WasmTrap,
    ProviderError,
    Internal,
    Cancelled,
}

impl ErrorKind {
    /// Every kind, in the order of the data-shapes table.
    pub const ALL: [ErrorKind; 21] = [
        ErrorKind::InvalidRequest,
        ErrorKind::PayloadTooLarge,
        ErrorKind::UnsupportedMediaType,
        ErrorKind::Unauthorized,
        ErrorKind::UnknownModel,
        ErrorKind::NotFound,
        ErrorKind::MethodNotAllowed,
        ErrorKind::ConfigurationError,
        ErrorKind::Conflict,
        ErrorKind::InvalidDescriptor,
        ErrorKind::InvalidSkill,
        ErrorKind::InstallFailed,
        ErrorKind::Overloaded,
        ErrorKind::RateLimited,
        ErrorKind::BudgetExceeded,
        ErrorKind::ChainExhausted,
        ErrorKind::Timeout,
        ErrorKind::WasmTrap,
        ErrorKind::ProviderError,
        ErrorKind::Internal,
        ErrorKind::Cancelled,
    ];

    /// The canonical token; for router-originated errors this is also `code`.
    pub const fn as_str(self) -> &'static str {
        match self {
            ErrorKind::InvalidRequest => "invalid_request",
            ErrorKind::PayloadTooLarge => "payload_too_large",
            ErrorKind::UnsupportedMediaType => "unsupported_media_type",
            ErrorKind::Unauthorized => "unauthorized",
            ErrorKind::UnknownModel => "unknown_model",
            ErrorKind::NotFound => "not_found",
            ErrorKind::MethodNotAllowed => "method_not_allowed",
            ErrorKind::ConfigurationError => "configuration_error",
            ErrorKind::Conflict => "conflict",
            ErrorKind::InvalidDescriptor => "invalid_descriptor",
            ErrorKind::InvalidSkill => "invalid_skill",
            ErrorKind::InstallFailed => "install_failed",
            ErrorKind::Overloaded => "overloaded",
            ErrorKind::RateLimited => "rate_limited",
            ErrorKind::BudgetExceeded => "budget_exceeded",
            ErrorKind::ChainExhausted => "chain_exhausted",
            ErrorKind::Timeout => "timeout",
            ErrorKind::WasmTrap => "wasm_trap",
            ErrorKind::ProviderError => "provider_error",
            ErrorKind::Internal => "internal",
            ErrorKind::Cancelled => "cancelled",
        }
    }

    /// The HTTP status of the kind. `provider_error` takes the provider's status on the value;
    /// this is the placeholder used when the kind stands alone.
    pub const fn default_status(self) -> u16 {
        match self {
            ErrorKind::InvalidRequest
            | ErrorKind::ConfigurationError
            | ErrorKind::InvalidDescriptor
            | ErrorKind::InvalidSkill => 400,
            ErrorKind::Unauthorized => 401,
            ErrorKind::UnknownModel | ErrorKind::NotFound => 404,
            ErrorKind::MethodNotAllowed => 405,
            ErrorKind::Conflict => 409,
            ErrorKind::PayloadTooLarge => 413,
            ErrorKind::UnsupportedMediaType => 415,
            ErrorKind::Cancelled => 499,
            ErrorKind::Internal | ErrorKind::ProviderError => 500,
            ErrorKind::InstallFailed | ErrorKind::ChainExhausted | ErrorKind::WasmTrap => 502,
            ErrorKind::Overloaded => 503,
            ErrorKind::RateLimited => 429,
            ErrorKind::BudgetExceeded => 429,
            ErrorKind::Timeout => 504,
        }
    }
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ErrorKind {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        ErrorKind::ALL
            .iter()
            .copied()
            .find(|kind| kind.as_str() == s)
            .ok_or_else(|| format!("unknown error kind: {s}"))
    }
}

/// `RouterError { kind, status, code, message, details? }` (D81).
///
/// For every router-originated error `code = kind`; for `provider_error` `code` is the
/// provider's code and `status` its status, message unchanged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouterError {
    pub kind: ErrorKind,
    pub status: u16,
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

impl RouterError {
    /// A router-originated error: `code = kind`, `status = kind.default_status()`.
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            status: kind.default_status(),
            code: kind.as_str().to_string(),
            message: message.into(),
            details: None,
        }
    }

    /// A provider's own error (D16, D81). The message is sanitized for record safety
    /// (S-07): control characters become spaces and the text is capped at 200 chars.
    pub fn provider_error(
        status: u16,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            kind: ErrorKind::ProviderError,
            status,
            code: code.into(),
            message: crate::text::sanitize_error_text(
                &message.into(),
                crate::text::MAX_ERROR_MESSAGE_CHARS,
            ),
            details: None,
        }
    }

    /// Merges `details` into the existing details object (an existing object keeps its
    /// keys; a non-object value is replaced).
    pub fn with_details(mut self, details: Value) -> Self {
        match (self.details.as_mut(), details) {
            (Some(Value::Object(existing)), Value::Object(new)) => {
                for (key, value) in new {
                    existing.insert(key, value);
                }
            }
            (_, details) => self.details = Some(details),
        }
        self
    }

    /// Merges one key into the `details` object (creating it when absent).
    fn with_detail(mut self, key: &str, value: Value) -> Self {
        match self.details.as_mut() {
            Some(Value::Object(existing)) => {
                existing.insert(key.to_string(), value);
            }
            _ => {
                let mut map = Map::new();
                map.insert(key.to_string(), value);
                self.details = Some(Value::Object(map));
            }
        }
        self
    }

    /// `invalid_request` with `details { field }` (merges into existing details).
    pub fn with_field(self, field: &str) -> Self {
        self.with_detail("field", Value::String(field.to_string()))
    }

    /// Actionable fix for the error: `details.hint` (merges into existing details; D264).
    pub fn with_hint(self, hint: impl Into<String>) -> Self {
        self.with_detail("hint", Value::String(hint.into()))
    }

    /// One copy-pasteable corrected value: `details.example` (merges; D264).
    pub fn with_example(self, example: impl Into<String>) -> Self {
        self.with_detail("example", Value::String(example.into()))
    }

    /// Documentation URL for the error: `details.docs` (merges; D264).
    pub fn with_docs(self, docs: impl Into<String>) -> Self {
        self.with_detail("docs", Value::String(docs.into()))
    }

    /// Documentation anchor for install/source errors (D264).
    pub const DOCS_INSTALL: &'static str =
        "https://github.com/aimlapi/atomic-router/blob/main/docs/plugins.md#install-update-remove";
    /// Documentation root for usage/admin errors (D264).
    pub const DOCS_USAGE: &'static str =
        "https://github.com/aimlapi/atomic-router/blob/main/docs/usage.md";

    /// `invalid_request` 400 with `details { field }` (D264).
    pub fn invalid_field(field: &str, message: impl Into<String>) -> Self {
        Self::new(ErrorKind::InvalidRequest, message).with_field(field)
    }

    /// `invalid_request` 400 with `details { field, hint, example? }` (D264).
    pub fn invalid_field_with(
        field: &str,
        message: impl Into<String>,
        hint: impl Into<String>,
        example: Option<&str>,
    ) -> Self {
        let error = Self::invalid_field(field, message).with_hint(hint);
        match example {
            Some(example) => error.with_example(example),
            None => error,
        }
    }

    /// `install_failed` 502 with `details { stage, hint }` (D264).
    pub fn install_failed_hint(
        stage: &str,
        message: impl Into<String>,
        hint: impl Into<String>,
    ) -> Self {
        Self::install_failed(stage, message).with_hint(hint)
    }

    /// `invalid_descriptor` 400 with `details { errors }` (D84, D108).
    pub fn invalid_descriptor(errors: Vec<String>) -> Self {
        Self::new(
            ErrorKind::InvalidDescriptor,
            format!("invalid descriptor: {}", errors.join("; ")),
        )
        .with_details(json!({ "errors": errors }))
    }

    /// `invalid_skill` 400 with `details { errors }` (D84, D108).
    pub fn invalid_skill(errors: Vec<String>) -> Self {
        Self::new(
            ErrorKind::InvalidSkill,
            format!("invalid skill: {}", errors.join("; ")),
        )
        .with_details(json!({ "errors": errors }))
    }

    /// `conflict` 409 for a colliding or reserved `mcp_name`, `details { mcp_name }` (D105).
    pub fn conflict_mcp_name(mcp_name: impl Into<String>) -> Self {
        let mcp_name = mcp_name.into();
        Self::new(
            ErrorKind::Conflict,
            format!("mcp_name already registered: {mcp_name}"),
        )
        .with_details(json!({ "mcp_name": mcp_name }))
        .with_hint(format!(
            "two plugins declare the same tool name \"{mcp_name}\" — remove or rename one of the plugins"
        ))
    }

    /// `conflict` 409 for a plugin slug owned by another plugin, `details { slug }` (D105).
    pub fn conflict_slug(slug: impl Into<String>) -> Self {
        let slug = slug.into();
        Self::new(
            ErrorKind::Conflict,
            format!("plugin slug already taken: {slug}"),
        )
        .with_details(json!({ "slug": slug }))
        .with_hint(
            "another plugin with the same file stem or asset is installed — remove it first (admin_plugins_remove <plugin id>) or rename the file",
        )
    }

    /// `install_failed` 502 with `details { stage }` (`fetch` | `describe` | `install`, D109).
    pub fn install_failed(stage: &str, message: impl Into<String>) -> Self {
        Self::new(ErrorKind::InstallFailed, message).with_details(json!({ "stage": stage }))
    }

    /// `not_found` 404 with `details { resource, id }` (D81).
    pub fn not_found(resource: &str, id: impl Into<String>) -> Self {
        let id = id.into();
        Self::new(ErrorKind::NotFound, format!("{resource} not found: {id}"))
            .with_details(json!({ "resource": resource, "id": id }))
    }

    /// `unauthorized` 401 (REST admin bearer check, D79).
    pub fn unauthorized() -> Self {
        Self::new(
            ErrorKind::Unauthorized,
            "missing or invalid admin bearer token",
        )
    }

    /// The OpenAI error envelope (Chat, Responses, Embeddings, Audio, Realtime rejects, `/v1/models`).
    pub fn openai_envelope(&self) -> Value {
        json!({
            "error": {
                "message": self.message,
                "type": self.code,
                "param": null,
                "code": self.code,
            }
        })
    }

    /// The Anthropic Messages error envelope; `type` is mapped from the status.
    pub fn anthropic_envelope(&self) -> Value {
        let kind = match self.status {
            400 => "invalid_request_error",
            401 => "authentication_error",
            403 => "permission_error",
            404 => "not_found_error",
            429 => "rate_limit_error",
            _ => "api_error",
        };
        json!({
            "type": "error",
            "error": { "type": kind, "message": self.message }
        })
    }

    /// The Decisions error envelope.
    pub fn decisions_envelope(&self) -> Value {
        json!({ "error": { "code": self.code, "message": self.message } })
    }

    /// The admin REST error envelope; `details` is omitted when none.
    pub fn admin_envelope(&self) -> Value {
        let mut error = Map::new();
        error.insert("code".to_string(), Value::String(self.code.clone()));
        error.insert("message".to_string(), Value::String(self.message.clone()));
        if let Some(details) = &self.details {
            error.insert("details".to_string(), details.clone());
        }
        json!({ "error": Value::Object(error) })
    }

    /// An MCP tool execution failure: `CallToolResult { isError: true, content: [text] }`
    /// carries this JSON text (D67, D81).
    pub fn mcp_tool_error_text(&self) -> String {
        self.admin_envelope().to_string()
    }
}

impl fmt::Display for RouterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {} (status {})",
            self.code, self.message, self.status
        )
    }
}

impl std::error::Error for RouterError {}

/// A JSON-RPC error object for MCP protocol failures (data-shapes §4, §7).
pub fn jsonrpc_error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message.into() }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn router_error_code_and_status() {
        let err = RouterError::new(ErrorKind::UnknownModel, "no such model")
            .with_details(json!({ "model": "m", "surface": "chat" }));
        assert_eq!(err.code, "unknown_model");
        assert_eq!(err.status, 404);
        let envelope = err.openai_envelope();
        assert_eq!(envelope["error"]["type"], "unknown_model");
        assert_eq!(envelope["error"]["code"], "unknown_model");
        assert!(envelope["error"]["param"].is_null());
        assert_eq!(envelope["error"]["message"], "no such model");
        let admin = err.admin_envelope();
        assert_eq!(admin["error"]["details"]["surface"], "chat");
        assert!(admin["error"].get("details").is_some());
    }

    #[test]
    fn details_are_omitted_when_none() {
        let err = RouterError::new(ErrorKind::NotFound, "not found");
        let admin = err.admin_envelope();
        assert!(admin["error"].get("details").is_none());
        assert_eq!(err.decisions_envelope()["error"]["code"], "not_found");
    }

    #[test]
    fn provider_error_sanitizes_message_and_caps_length() {
        let long = format!("first line\n\tsecond {}", "z".repeat(400));
        let err = RouterError::provider_error(502, "upstream", long);
        assert_eq!(
            err.message.chars().count(),
            crate::text::MAX_ERROR_MESSAGE_CHARS
        );
        assert!(
            !err.message.chars().any(char::is_control),
            "{:?}",
            err.message
        );
        assert!(err.message.starts_with("first line second "));
        assert_eq!(
            RouterError::provider_error(400, "bad", "a\r\nb").message,
            "a b"
        );
    }

    #[test]
    fn provider_error_keeps_code_and_status() {
        let err = RouterError::provider_error(429, "rate_limited", "slow down");
        assert_eq!(err.kind, ErrorKind::ProviderError);
        assert_eq!(err.code, "rate_limited");
        assert_eq!(err.status, 429);
        assert_eq!(err.openai_envelope()["error"]["code"], "rate_limited");
    }

    #[test]
    fn anthropic_types_map_from_status() {
        assert_eq!(
            RouterError::new(ErrorKind::InvalidRequest, "x").anthropic_envelope()["error"]["type"],
            "invalid_request_error"
        );
        assert_eq!(
            RouterError::new(ErrorKind::NotFound, "x").anthropic_envelope()["error"]["type"],
            "not_found_error"
        );
        assert_eq!(
            RouterError::new(ErrorKind::Internal, "x").anthropic_envelope()["error"]["type"],
            "api_error"
        );
    }

    #[test]
    fn details_helpers_merge_into_one_object() {
        let err = RouterError::invalid_field_with(
            "source",
            "bad source",
            "fix the source",
            Some("file:/abs/a.wasm"),
        )
        .with_docs(RouterError::DOCS_INSTALL);
        let admin = err.admin_envelope();
        let details = &admin["error"]["details"];
        assert_eq!(details["field"], "source");
        assert_eq!(details["hint"], "fix the source");
        assert_eq!(details["example"], "file:/abs/a.wasm");
        assert_eq!(details["docs"], RouterError::DOCS_INSTALL);

        let merged = RouterError::new(ErrorKind::InvalidRequest, "x")
            .with_details(json!({ "field": "source" }))
            .with_details(json!({ "bytes": 12 }))
            .with_hint("hi")
            .with_example("ex")
            .with_field("value");
        assert_eq!(
            merged.details,
            Some(json!({
                "field": "value",
                "bytes": 12,
                "hint": "hi",
                "example": "ex",
            }))
        );
        assert_eq!(merged.admin_envelope()["error"]["details"]["hint"], "hi");
        // Data-plane envelopes stay unchanged: no details key.
        let openai = merged.openai_envelope();
        assert!(openai["error"].get("details").is_none());
        let anthropic = merged.anthropic_envelope();
        assert!(anthropic["error"].get("details").is_none());
        let decisions = merged.decisions_envelope();
        assert!(decisions["error"].get("details").is_none());
    }

    #[test]
    fn invalid_field_and_install_failed_helpers() {
        let invalid = RouterError::invalid_field("model", "missing");
        assert_eq!(invalid.kind, ErrorKind::InvalidRequest);
        assert_eq!(invalid.status, 400);
        assert_eq!(invalid.details, Some(json!({ "field": "model" })));

        let failed = RouterError::install_failed_hint("fetch", "boom", "retry later");
        assert_eq!(failed.kind, ErrorKind::InstallFailed);
        assert_eq!(failed.status, 502);
        assert_eq!(
            failed.details,
            Some(json!({ "stage": "fetch", "hint": "retry later" }))
        );

        let slug = RouterError::conflict_slug("s");
        assert!(slug.details.as_ref().unwrap()["hint"].is_string());
        let mcp = RouterError::conflict_mcp_name("n");
        assert!(mcp.details.as_ref().unwrap()["hint"].is_string());
    }

    #[test]
    fn kind_tokens_round_trip_and_have_statuses() {
        for kind in ErrorKind::ALL {
            let token = kind.as_str();
            assert_eq!(token.parse::<ErrorKind>().unwrap(), kind);
            let json = serde_json::to_string(&kind).unwrap();
            assert_eq!(json, format!("\"{token}\""));
        }
        assert_eq!(ErrorKind::Cancelled.default_status(), 499);
        assert_eq!(ErrorKind::InstallFailed.default_status(), 502);
    }
}
