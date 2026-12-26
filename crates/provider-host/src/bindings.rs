//! WIT bindings for `atomic-router:provider@0.3.0` and the descriptor JSON view
//! (provider-contract.md "Descriptor JSON view").

use wasmtime::component::bindgen;

/// Host-side state of one `ws-handle` resource (host_api's WebSocket connection).
pub struct WsHandle {
    pub stream: Option<
        tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
    >,
}

bindgen!({
    path: "../../wit",
    world: "provider-world",
    with: {
        "wasi": wasmtime_wasi::p3::bindings,
        "atomic-router:provider/host-api@0.3.0.ws-handle": WsHandle,
    },
    imports: { default: async },
    exports: { default: async | store },
    require_store_data_send: true,
});

use crate::bindings::atomic_router::provider::types as wit;

/// The contract string every compatible plugin must report (D84).
pub const CONTRACT: &str = "atomic-router:provider@0.3.0";

fn surface_token(surface: &wit::Surface) -> &'static str {
    match surface {
        wit::Surface::Chat => "chat",
        wit::Surface::Realtime => "realtime",
        wit::Surface::Decision => "decision",
        wit::Surface::AudioTts => "audio_tts",
        wit::Surface::AudioStt => "audio_stt",
        wit::Surface::Embedding => "embedding",
        wit::Surface::Tool => "tool",
        wit::Surface::Media => "media",
    }
}

fn entry_kind_token(kind: &wit::EntryKind) -> &'static str {
    match kind {
        wit::EntryKind::Tool => "tool",
        wit::EntryKind::Media => "media",
    }
}

fn setting_kind_token(kind: &wit::SettingKind) -> &'static str {
    match kind {
        wit::SettingKind::String => "string",
        wit::SettingKind::Secret => "secret",
        wit::SettingKind::Bool => "bool",
        wit::SettingKind::Number => "number",
        wit::SettingKind::Url => "url",
    }
}

fn price_json(price: &wit::Price) -> serde_json::Value {
    serde_json::json!({
        "currency": price.currency,
        "rules": price.rules.iter().map(|rule| serde_json::json!({
            "measure": rule.measure,
            "rate": rule.rate,
            "per": rule.per,
        })).collect::<Vec<_>>(),
    })
}

/// Parses a JSON Schema string into its JSON object; on failure keeps the raw string so
/// `shared::validate` reports `invalid_descriptor`.
fn schema_value(text: &str) -> serde_json::Value {
    match serde_json::from_str::<serde_json::Value>(text) {
        Ok(value) if value.is_object() => value,
        Ok(value) => value,
        Err(_) => serde_json::Value::String(text.to_string()),
    }
}

/// Converts a WIT `descriptor` into the snake_case JSON view used by validation,
/// the catalog and the admin API (provider-contract.md, D95).
pub fn descriptor_to_json(descriptor: &wit::Descriptor) -> serde_json::Value {
    let models: Vec<serde_json::Value> = descriptor
        .models
        .iter()
        .map(|model| {
            serde_json::json!({
                "declared_name": model.declared_name,
                "surface": surface_token(&model.surface),
                "capabilities": model.capabilities,
                "price": price_json(&model.price),
                "timeout_ms": model.timeout_ms,
            })
        })
        .collect();
    let entries: Vec<serde_json::Value> = descriptor
        .entries
        .iter()
        .map(|entry| {
            let manifest = &entry.manifest;
            serde_json::json!({
                "kind": entry_kind_token(&entry.kind),
                "manifest": {
                    "name": manifest.name,
                    "description": manifest.description,
                    "input_schema": schema_value(&manifest.input_schema),
                    "output_schema": manifest
                        .output_schema
                        .as_ref()
                        .map(|text| schema_value(text))
                        .unwrap_or(serde_json::Value::Null),
                    "tags": manifest.tags,
                    "price": price_json(&manifest.price),
                    "timeout_ms": manifest.timeout_ms,
                },
            })
        })
        .collect();
    let skills: Vec<serde_json::Value> = descriptor
        .skills
        .iter()
        .map(|skill| {
            serde_json::json!({
                "name": skill.name,
                "description": skill.description,
                "files": skill.files.iter().map(|file| serde_json::json!({
                    "path": file.path,
                    "contents": file.contents,
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    let settings: Vec<serde_json::Value> = descriptor
        .settings
        .iter()
        .map(|setting| {
            serde_json::json!({
                "name": setting.name,
                "kind": setting_kind_token(&setting.kind),
                "required": setting.required,
                "default": setting.default,
                "description": setting.description,
            })
        })
        .collect();
    serde_json::json!({
        "contract": descriptor.contract,
        "models": models,
        "entries": entries,
        "skills": skills,
        "settings": settings,
        "hosts": descriptor.hosts,
        "dependencies": descriptor.dependencies,
        "catalog_ttl_s": descriptor.catalog_ttl_s,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptor_json_carries_contract_020_fields() {
        let descriptor = wit::Descriptor {
            contract: CONTRACT.to_string(),
            models: vec![],
            entries: vec![],
            skills: vec![],
            settings: vec![],
            hosts: vec!["api.example.com".to_string()],
            dependencies: vec!["github:org/repo:dep.wasm".to_string()],
            catalog_ttl_s: 86400,
        };
        let json = descriptor_to_json(&descriptor);
        assert_eq!(json["contract"], "atomic-router:provider@0.3.0");
        assert_eq!(
            json["dependencies"],
            serde_json::json!(["github:org/repo:dep.wasm"])
        );
        assert_eq!(json["catalog_ttl_s"], 86400);
        assert_eq!(json["hosts"], serde_json::json!(["api.example.com"]));
    }

    #[test]
    fn descriptor_json_carries_timeout_ms_number_or_null() {
        let descriptor = wit::Descriptor {
            contract: CONTRACT.to_string(),
            models: vec![wit::Model {
                declared_name: "m".to_string(),
                surface: wit::Surface::Chat,
                capabilities: vec![],
                price: wit::Price {
                    currency: "USD".to_string(),
                    rules: vec![],
                },
                timeout_ms: Some(604_800_000),
            }],
            entries: vec![wit::Entry {
                kind: wit::EntryKind::Tool,
                manifest: wit::Manifest {
                    name: "search".to_string(),
                    description: "search".to_string(),
                    input_schema: r#"{"type":"object"}"#.to_string(),
                    output_schema: None,
                    tags: vec![],
                    price: wit::Price {
                        currency: "USD".to_string(),
                        rules: vec![],
                    },
                    timeout_ms: None,
                },
            }],
            skills: vec![],
            settings: vec![],
            hosts: vec![],
            dependencies: vec![],
            catalog_ttl_s: 0,
        };
        let json = descriptor_to_json(&descriptor);
        assert_eq!(json["models"][0]["timeout_ms"], 604_800_000u64);
        assert_eq!(
            json["entries"][0]["manifest"]["timeout_ms"],
            serde_json::Value::Null
        );
    }
}
