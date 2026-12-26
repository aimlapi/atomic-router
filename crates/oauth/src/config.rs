//! The descriptor `oauth` block JSON view (contract 0.4.0, D270) as persisted in
//! `oauth_configs` and read by the manager.

use serde::{Deserialize, Serialize};

/// `descriptor.oauth` (snake_case JSON view).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OauthBlock {
    pub name: String,
    #[serde(default)]
    pub flow: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub resource: Option<String>,
    #[serde(default)]
    pub issuer: Option<String>,
    #[serde(default)]
    pub authorization_endpoint: Option<String>,
    #[serde(default)]
    pub token_endpoint: Option<String>,
    #[serde(default)]
    pub device_authorization_endpoint: Option<String>,
    #[serde(default)]
    pub revocation_endpoint: Option<String>,
    #[serde(default)]
    pub registration_endpoint: Option<String>,
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub client_auth: String,
    #[serde(default)]
    pub client_secret_setting: Option<String>,
    #[serde(default)]
    pub redirect_uri: Option<String>,
    #[serde(default)]
    pub extra_authorize_params: Vec<(String, String)>,
}

impl OauthBlock {
    pub fn parse(json: &str) -> Result<Self, String> {
        let mut block: OauthBlock =
            serde_json::from_str(json).map_err(|error| format!("invalid oauth block: {error}"))?;
        if block.client_auth.is_empty() {
            block.client_auth = "none".to_string();
        }
        if block.flow.is_empty() {
            block.flow = "authorization_code".to_string();
        }
        Ok(block)
    }

    pub fn requested_scope(&self) -> String {
        self.scopes.join(" ")
    }
}

/// Flow tokens used on the wire and in `oauth_flows.flow`.
pub const FLOW_AUTHORIZATION_CODE: &str = "authorization_code";
pub const FLOW_DEVICE_CODE: &str = "device_code";
pub const FLOW_CLIENT_CREDENTIALS: &str = "client_credentials";
