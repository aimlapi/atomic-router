//! Test dependency fixture: exposes the `dep_echo` tool under contract 0.2.0 (D148).

use atomic_router_provider_sdk::atomic_router::provider::types::*;

struct Component;

const CONTRACT: &str = "atomic-router:provider@0.4.0";

fn descriptor() -> Descriptor {
    Descriptor {
        contract: CONTRACT.to_string(),
        models: vec![],
        entries: vec![
            Entry {
                kind: EntryKind::Tool,
                manifest: Manifest {
                    name: "dep_echo".to_string(),
                    description: "Echo a message from the dependency fixture".to_string(),
                    input_schema: r#"{"type":"object","properties":{"message":{"type":"string"}},"required":["message"]}"#.to_string(),
                    output_schema: None,
                    tags: vec!["echo".to_string(), "test".to_string()],
                    price: Price {
                        currency: "USD".to_string(),
                        rules: vec![PriceRule {
                            measure: "calls".to_string(),
                            rate: 0.25,
                            per: 1.0,
                        }],
                    },
                    timeout_ms: None,
                },
            },
            Entry {
                kind: EntryKind::Media,
                manifest: Manifest {
                    name: "dep_slow".to_string(),
                    description: "A media entry that exceeds its deadline".to_string(),
                    input_schema: r#"{"type":"object"}"#.to_string(),
                    output_schema: None,
                    tags: vec!["slow".to_string(), "test".to_string()],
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
            },
        ],
        skills: vec![],
        settings: vec![],
        hosts: vec![],
        dependencies: vec![],
        catalog_ttl_s: 0,
        oauth: None,
    }
}

impl atomic_router_provider_sdk::exports::atomic_router::provider::provider::Guest for Component {
    fn describe() -> Result<Descriptor, ProviderError> {
        Ok(descriptor())
    }

    fn install() -> Result<InstallReport, ProviderError> {
        Ok(InstallReport { message: None })
    }

    fn sync() -> Result<SyncReport, ProviderError> {
        Ok(SyncReport { message: None })
    }

    async fn invoke(call: Invocation) -> Result<CallResult, ProviderError> {
        if call.surface == Surface::Media && call.entry.as_deref() == Some("dep_slow") {
            loop {
                std::hint::spin_loop();
            }
        }
        if call.surface != Surface::Tool || call.entry.as_deref() != Some("dep_echo") {
            return Err(ProviderError {
                status: 400,
                code: "invalid_request".to_string(),
                message: "unknown entry".to_string(),
            });
        }
        let request: serde_json::Value =
            serde_json::from_slice(&call.payload).map_err(|error| ProviderError {
                status: 400,
                code: "invalid_request".to_string(),
                message: format!("bad payload: {error}"),
            })?;
        let message = request
            .get("arguments")
            .and_then(|arguments| arguments.get("message"))
            .and_then(|message| message.as_str())
            .unwrap_or_default();
        if message == "fail" {
            return Err(ProviderError {
                status: 400,
                code: "dep_error".to_string(),
                message: "dep_echo failed".to_string(),
            });
        }
        if message == "timeout" {
            loop {
                std::hint::spin_loop();
            }
        }
        let response = serde_json::json!({
            "schema": "atomic-router.opaque.response/v1",
            "content": [{"type": "text", "text": format!("dep_echo: {message}")}],
            "is_error": false,
            "usage": {"measures": {"calls": 1}},
        });
        Ok(CallResult::Complete(
            serde_json::to_vec(&response).unwrap_or_default(),
        ))
    }
}

atomic_router_provider_sdk::export!(Component);
