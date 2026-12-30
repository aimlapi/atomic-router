//! WIT bindings for `atomic-router:provider@0.4.0` and the descriptor JSON view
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

/// Host-side state of one `http-stream-handle` resource: an mpsc receiver fed by a task
/// that reads the still-open reqwest response body chunk by chunk.
pub type HttpStreamReceiver =
    std::sync::Arc<tokio::sync::Mutex<tokio::sync::mpsc::Receiver<Result<Vec<u8>, String>>>>;

pub struct HttpStreamHandle {
    pub receiver: HttpStreamReceiver,
}

bindgen!({
    path: "../../wit",
    world: "provider-world",
    with: {
        "wasi": wasmtime_wasi::p3::bindings,
        "atomic-router:provider/host-api@0.4.0.ws-handle": WsHandle,
        "atomic-router:provider/http-stream@0.4.0.http-stream-handle": HttpStreamHandle,
    },
    imports: { default: async },
    exports: { default: async | store },
    require_store_data_send: true,
});

use crate::bindings::atomic_router::provider::types as wit;

/// The contract string every compatible plugin must report (D84).
pub const CONTRACT: &str = "atomic-router:provider@0.4.0";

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
        wit::SettingKind::Oauth => "oauth",
    }
}

fn oauth_flow_token(flow: &wit::OauthFlow) -> &'static str {
    match flow {
        wit::OauthFlow::AuthorizationCode => "authorization_code",
        wit::OauthFlow::DeviceCode => "device_code",
        wit::OauthFlow::ClientCredentials => "client_credentials",
    }
}

fn oauth_client_auth_token(auth: &wit::OauthClientAuth) -> &'static str {
    match auth {
        wit::OauthClientAuth::None => "none",
        wit::OauthClientAuth::ClientSecretPost => "client_secret_post",
        wit::OauthClientAuth::ClientSecretBasic => "client_secret_basic",
    }
}

fn oauth_json(oauth: &Option<wit::OauthConfig>) -> serde_json::Value {
    match oauth {
        None => serde_json::Value::Null,
        Some(config) => serde_json::json!({
            "name": config.name,
            "flow": oauth_flow_token(&config.flow),
            "scopes": config.scopes,
            "resource": config.resource,
            "issuer": config.issuer,
            "authorization_endpoint": config.authorization_endpoint,
            "token_endpoint": config.token_endpoint,
            "device_authorization_endpoint": config.device_authorization_endpoint,
            "revocation_endpoint": config.revocation_endpoint,
            "registration_endpoint": config.registration_endpoint,
            "client_id": config.client_id,
            "client_auth": oauth_client_auth_token(&config.client_auth),
            "client_secret_setting": config.client_secret_setting,
            "redirect_uri": config.redirect_uri,
            "extra_authorize_params": config
                .extra_authorize_params
                .iter()
                .map(|(name, value)| serde_json::json!([name, value]))
                .collect::<Vec<_>>(),
        }),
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
        "oauth": oauth_json(&descriptor.oauth),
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
            oauth: None,
        };
        let json = descriptor_to_json(&descriptor);
        assert_eq!(json["contract"], "atomic-router:provider@0.4.0");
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
            oauth: None,
        };
        let json = descriptor_to_json(&descriptor);
        assert_eq!(json["models"][0]["timeout_ms"], 604_800_000u64);
        assert_eq!(
            json["entries"][0]["manifest"]["timeout_ms"],
            serde_json::Value::Null
        );
    }
}
