//! Host-managed OAuth for provider plugins (contract 0.4.0, D270–D272): discovery
//! (RFC 9728/8414), dynamic client registration (RFC 7591), PKCE S256, `state`, `iss`
//! validation (RFC 9207), authorization-code + loopback callback, paste-redirect
//! completion, device code (RFC 8628), client credentials, refresh single-flight with
//! rotation, and revocation (RFC 7009).

pub mod config;
pub mod discovery;
pub mod flow;
pub mod http;
pub mod manager;
pub mod opener;
pub mod pkce;
pub mod register;

pub use config::{FLOW_AUTHORIZATION_CODE, FLOW_CLIENT_CREDENTIALS, FLOW_DEVICE_CODE, OauthBlock};
pub use manager::{
    CallbackOutcome, OauthFlowInfo, OauthManager, OauthStartResult, OauthStatus, StartArgs,
};
pub use opener::{BrowserOpener, NoBrowser, OpenBrowser};
