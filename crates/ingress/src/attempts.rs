//! Attempt failure classification and last-failure-wins mapping (D56, D81, D109).

use atomic_router_provider_host::HostError;
use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::surface::AttemptStatus;
pub use atomic_router_telemetry::CallTracker;
use serde_json::json;

/// The failure of one attempt before commit (D81).
#[derive(Debug, Clone)]
pub enum AttemptFailure {
    /// A provider-error returned by the module (status/code/message kept verbatim).
    Provider(RouterError),
    /// A deadline hit (`first_event_ms` or `total_ms`).
    Timeout { deadline: &'static str },
    /// Trap, CPU budget or memory limit.
    Trap(String),
    /// `provider-error{400, missing_setting}` → `configuration_error`.
    MissingSetting { plugin_id: String, setting: String },
    /// Module protocol failure (undecodable or schema-less envelope).
    Protocol(String),
    /// In-band provider stream `finish` with `reason = "error"` before any response
    /// event was written to the client (no HTTP status was observed).
    ProviderEvent {
        code: String,
        message: String,
        provider: Option<String>,
    },
}

/// Percent-encodes one path segment for admin URLs (`[A-Za-z0-9._~-]` unreserved).
fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

impl AttemptFailure {
    /// Last-failure-wins: the router error the client sees when this was the last attempt.
    pub fn to_router_error(&self) -> RouterError {
        match self {
            AttemptFailure::Provider(error) => error.clone(),
            AttemptFailure::Timeout { deadline } => RouterError::new(
                ErrorKind::Timeout,
                format!("timed out (deadline: {deadline})"),
            )
            .with_details(json!({ "deadline": deadline })),
            AttemptFailure::Trap(message) => {
                RouterError::new(ErrorKind::WasmTrap, format!("wasm trap: {message}"))
            }
            AttemptFailure::MissingSetting { plugin_id, setting } => RouterError::new(
                ErrorKind::ConfigurationError,
                format!(
                    "missing required setting `{setting}` for plugin {plugin_id}; set it in the admin UI (Plugins) or PUT /api/v1/admin/settings/{}/{} with {{\"value\":\"<your key>\"}}",
                    percent_encode(plugin_id),
                    percent_encode(setting),
                ),
            )
            .with_details(json!({ "plugin_id": plugin_id, "setting": setting }))
            .with_hint("set the key on Plugins → the plugin → Settings, or call admin_settings_set")
            .with_example(format!(
                "PUT /api/v1/admin/settings/{}/{} with {{\"value\":\"<your key>\"}}",
                percent_encode(plugin_id),
                percent_encode(setting),
            )),
            AttemptFailure::Protocol(message) => {
                RouterError::new(ErrorKind::ChainExhausted, message.clone())
            }
            AttemptFailure::ProviderEvent {
                code,
                message,
                provider,
            } => {
                let error = RouterError::provider_error(502, code.clone(), message.clone());
                match provider {
                    Some(provider) if !provider.is_empty() => {
                        error.with_details(json!({ "provider": provider }))
                    }
                    _ => error,
                }
            }
        }
    }

    /// `request_attempts.status` for this failure.
    pub fn status(&self) -> AttemptStatus {
        match self {
            AttemptFailure::Timeout { .. } => AttemptStatus::Timeout,
            _ => AttemptStatus::Error,
        }
    }

    /// `request_attempts.http_status`: the provider-error status only, else NULL (D109).
    pub fn http_status(&self) -> Option<i64> {
        match self {
            AttemptFailure::Provider(error) => Some(error.status as i64),
            AttemptFailure::MissingSetting { .. } => Some(400),
            _ => None,
        }
    }

    /// `error_code`: the router error `code` (provider code for provider errors).
    pub fn error_code(&self) -> String {
        match self {
            AttemptFailure::Provider(error) => error.code.clone(),
            AttemptFailure::Timeout { .. } => "timeout".to_string(),
            AttemptFailure::Trap(_) => "wasm_trap".to_string(),
            AttemptFailure::MissingSetting { .. } => "configuration_error".to_string(),
            AttemptFailure::Protocol(_) => "chain_exhausted".to_string(),
            AttemptFailure::ProviderEvent { code, .. } => code.clone(),
        }
    }

    /// `error_message`: the router error message (never content or secrets).
    pub fn error_message(&self) -> String {
        match self {
            AttemptFailure::ProviderEvent { message, .. } => message.clone(),
            _ => self.to_router_error().message,
        }
    }
}

/// Maps one host invocation error to the attempt failure kinds of D81.
pub fn classify_host_error(plugin_id: &str, error: HostError) -> AttemptFailure {
    classify_host_error_with_deadline(plugin_id, error, "first_event_ms")
}

/// [`classify_host_error`] with the config key that names a host timeout (D248).
pub fn classify_host_error_with_deadline(
    plugin_id: &str,
    error: HostError,
    timeout_deadline: &'static str,
) -> AttemptFailure {
    match error {
        HostError::Timeout => AttemptFailure::Timeout {
            deadline: timeout_deadline,
        },
        HostError::Trap(message) => AttemptFailure::Trap(message),
        HostError::Provider {
            status,
            code,
            message,
        } => {
            if status == 400 && code == "missing_setting" {
                let (plugin, setting) = missing_setting_target(plugin_id, &message);
                AttemptFailure::MissingSetting {
                    plugin_id: plugin,
                    setting,
                }
            } else {
                AttemptFailure::Provider(
                    RouterError::provider_error(status, code, message)
                        .with_details(json!({ "provider": plugin_id })),
                )
            }
        }
        HostError::Protocol(message) | HostError::NotComponent(message) => {
            AttemptFailure::Protocol(message)
        }
    }
}

/// Splits a dependency-qualified missing-setting message (`"api_key (dependency <plugin
/// key>)"`, D347) into the plugin that declares the setting and the setting name; an
/// unqualified message keeps the called plugin.
fn missing_setting_target(plugin_id: &str, message: &str) -> (String, String) {
    if let Some((setting, rest)) = message.split_once(" (dependency ")
        && let Some(dependency) = rest.strip_suffix(')')
        && !dependency.is_empty()
    {
        return (dependency.to_string(), setting.to_string());
    }
    (plugin_id.to_string(), message.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_setting_is_configuration_error_with_details() {
        let failure = classify_host_error(
            "local:x",
            HostError::Provider {
                status: 400,
                code: "missing_setting".to_string(),
                message: "api_key".to_string(),
            },
        );
        let error = failure.to_router_error();
        assert_eq!(error.kind, ErrorKind::ConfigurationError);
        assert_eq!(error.status, 400);
        assert_eq!(error.code, "configuration_error");
        assert_eq!(
            error.details,
            Some(json!({
                "plugin_id": "local:x",
                "setting": "api_key",
                "hint": "set the key on Plugins → the plugin → Settings, or call admin_settings_set",
                "example": "PUT /api/v1/admin/settings/local%3Ax/api_key with {\"value\":\"<your key>\"}",
            }))
        );
        assert!(
            error
                .message
                .contains("PUT /api/v1/admin/settings/local%3Ax/api_key")
        );
        assert!(!error.message.contains("<plugin_id>"));
        assert_eq!(failure.status(), AttemptStatus::Error);
        assert_eq!(failure.http_status(), Some(400));
    }

    #[test]
    fn provider_error_is_kept_verbatim() {
        let failure = classify_host_error(
            "local:x",
            HostError::Provider {
                status: 429,
                code: "rate_limited".to_string(),
                message: "slow down".to_string(),
            },
        );
        let error = failure.to_router_error();
        assert_eq!(error.kind, ErrorKind::ProviderError);
        assert_eq!(error.status, 429);
        assert_eq!(error.code, "rate_limited");
        assert_eq!(error.message, "slow down");
        assert_eq!(failure.http_status(), Some(429));
    }

    #[test]
    fn timeout_trap_and_protocol_map_to_their_kinds() {
        let timeout = AttemptFailure::Timeout {
            deadline: "first_event_ms",
        };
        let error = timeout.to_router_error();
        assert_eq!(error.kind, ErrorKind::Timeout);
        assert_eq!(error.status, 504);
        assert_eq!(error.details, Some(json!({"deadline": "first_event_ms"})));
        assert_eq!(timeout.status(), AttemptStatus::Timeout);
        assert_eq!(timeout.http_status(), None);

        let trap = classify_host_error("local:x", HostError::Trap("boom".to_string()));
        assert_eq!(trap.to_router_error().kind, ErrorKind::WasmTrap);
        assert_eq!(trap.to_router_error().status, 502);

        let protocol = classify_host_error("local:x", HostError::Protocol("bad".to_string()));
        assert_eq!(protocol.to_router_error().kind, ErrorKind::ChainExhausted);
    }
}
