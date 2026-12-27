//! OAuth discovery: RFC 9728 Protected Resource Metadata (PRM) → RFC 8414 / OpenID
//! Connect Authorization Server metadata (D271).

use serde_json::Value;
use url::Url;

use crate::config::OauthBlock;

/// Validated Authorization Server metadata used to start a flow.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Resolved {
    pub issuer: Option<String>,
    pub authorization_endpoint: Option<String>,
    pub token_endpoint: String,
    pub device_authorization_endpoint: Option<String>,
    pub revocation_endpoint: Option<String>,
    pub registration_endpoint: Option<String>,
    /// `authorization_response_iss_parameter_supported` (RFC 9207): require exact `iss`.
    pub iss_required: bool,
    pub token_endpoint_auth_methods: Option<Vec<String>>,
    pub discovered: bool,
}

/// An absolute `https` URL; loopback `http` (`127.0.0.1`, `localhost`, `[::1]`) is allowed
/// for tests/dev.
pub fn endpoint_url_ok(value: &str) -> bool {
    let Ok(url) = Url::parse(value) else {
        return false;
    };
    if url.fragment().is_some() {
        return false;
    }
    match url.scheme() {
        "https" => url.host_str().is_some(),
        "http" => match url.host_str() {
            Some(host) => matches!(host, "127.0.0.1" | "localhost" | "::1" | "[::1]"),
            None => false,
        },
        _ => false,
    }
}

/// `origin` (scheme://host[:port]) of a parsed URL.
fn origin(url: &Url) -> Option<String> {
    let host = url.host_str()?;
    let host = match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    };
    Some(format!("{}://{host}", url.scheme()))
}

/// The `.well-known` URL candidates for a resource (RFC 9728 §3.1): path-inserted first,
/// then the root well-known.
pub fn prm_urls(resource: &str) -> Vec<String> {
    let Ok(url) = Url::parse(resource) else {
        return Vec::new();
    };
    let Some(origin) = origin(&url) else {
        return Vec::new();
    };
    let path = url.path().trim_end_matches('/');
    let mut urls = Vec::new();
    if !path.is_empty() && path != "/" {
        urls.push(format!(
            "{origin}/.well-known/oauth-protected-resource{path}"
        ));
    }
    urls.push(format!("{origin}/.well-known/oauth-protected-resource"));
    urls
}

/// The AS metadata URL candidates for an issuer in RFC 8414 §3.1 / OpenID Connect order:
/// `/.well-known/oauth-authorization-server{path}`, then
/// `/.well-known/openid-configuration{path}`, then `{path}/.well-known/openid-configuration`.
pub fn as_metadata_urls(issuer: &str) -> Vec<String> {
    let Ok(url) = Url::parse(issuer) else {
        return Vec::new();
    };
    let Some(origin) = origin(&url) else {
        return Vec::new();
    };
    let path = url.path().trim_end_matches('/');
    let mut urls = vec![format!(
        "{origin}/.well-known/oauth-authorization-server{path}"
    )];
    urls.push(format!("{origin}/.well-known/openid-configuration{path}"));
    if !path.is_empty() {
        urls.push(format!("{origin}{path}/.well-known/openid-configuration"));
    }
    let mut deduped = Vec::new();
    for url in urls {
        if !deduped.contains(&url) {
            deduped.push(url);
        }
    }
    deduped
}

fn parse_json(outcome: &crate::http::HttpOutcome) -> Result<Value, String> {
    serde_json::from_slice(&outcome.body).map_err(|error| format!("invalid JSON response: {error}"))
}

/// Fetches Protected Resource Metadata and returns the authorization servers.
pub async fn fetch_prm(http: &reqwest::Client, resource: &str) -> Result<Vec<String>, String> {
    let candidates = prm_urls(resource);
    if candidates.is_empty() {
        return Err(format!("invalid resource URL {resource:?}"));
    }
    let mut errors = Vec::new();
    let mut found: Option<Value> = None;
    for url in &candidates {
        match crate::http::get(
            http,
            url,
            &[("accept".to_string(), "application/json".to_string())],
        )
        .await
        {
            Ok(outcome) if outcome.status == 200 => match parse_json(&outcome) {
                Ok(value) => {
                    found = Some(value);
                    break;
                }
                Err(error) => errors.push(format!("{url}: {error}")),
            },
            Ok(outcome) => errors.push(format!("{url}: HTTP {}", outcome.status)),
            Err(error) => errors.push(error),
        }
    }
    let Some(prm) = found else {
        return Err(format!(
            "protected resource metadata not found for {resource}: {}",
            errors.join("; ")
        ));
    };
    if let Some(declared) = prm.get("resource").and_then(Value::as_str) {
        if declared.trim_end_matches('/') != resource.trim_end_matches('/') {
            return Err(format!(
                "protected resource metadata resource mismatch: expected {resource}, got {declared}"
            ));
        }
    } else {
        return Err("protected resource metadata has no resource".to_string());
    }
    let servers: Vec<String> = prm
        .get("authorization_servers")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if servers.is_empty() {
        return Err("protected resource metadata has no authorization_servers".to_string());
    }
    Ok(servers)
}

fn parse_as_metadata(value: &Value, issuer: &str) -> Result<Resolved, String> {
    let metadata_issuer = value
        .get("issuer")
        .and_then(Value::as_str)
        .ok_or_else(|| "authorization server metadata has no issuer".to_string())?;
    if metadata_issuer != issuer {
        return Err(format!(
            "authorization server metadata issuer mismatch: expected {issuer}, got {metadata_issuer}"
        ));
    }
    let authorization_endpoint = value
        .get("authorization_endpoint")
        .and_then(Value::as_str)
        .map(str::to_string);
    let token_endpoint = value
        .get("token_endpoint")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| "authorization server metadata has no token_endpoint".to_string())?;
    if !endpoint_url_ok(&token_endpoint) {
        return Err(format!(
            "authorization server token_endpoint must be an https URL, got {token_endpoint:?}"
        ));
    }
    if let Some(endpoint) = &authorization_endpoint
        && !endpoint_url_ok(endpoint)
    {
        return Err(format!(
            "authorization server authorization_endpoint must be an https URL, got {endpoint:?}"
        ));
    }
    let methods: Vec<String> = value
        .get("code_challenge_methods_supported")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if !methods.iter().any(|method| method == "S256") {
        return Err(
            "authorization server metadata does not advertise code_challenge_methods_supported S256"
                .to_string(),
        );
    }
    for key in [
        "device_authorization_endpoint",
        "revocation_endpoint",
        "registration_endpoint",
    ] {
        if let Some(endpoint) = value.get(key).and_then(Value::as_str)
            && !endpoint_url_ok(endpoint)
        {
            return Err(format!(
                "authorization server {key} must be an https URL, got {endpoint:?}"
            ));
        }
    }
    Ok(Resolved {
        issuer: Some(metadata_issuer.to_string()),
        authorization_endpoint,
        token_endpoint,
        device_authorization_endpoint: value
            .get("device_authorization_endpoint")
            .and_then(Value::as_str)
            .map(str::to_string),
        revocation_endpoint: value
            .get("revocation_endpoint")
            .and_then(Value::as_str)
            .map(str::to_string),
        registration_endpoint: value
            .get("registration_endpoint")
            .and_then(Value::as_str)
            .map(str::to_string),
        iss_required: value
            .get("authorization_response_iss_parameter_supported")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        token_endpoint_auth_methods: value
            .get("token_endpoint_auth_methods_supported")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            }),
        discovered: true,
    })
}

/// Fetches and validates AS metadata for `issuer`, trying the RFC 8414 / OIDC well-known
/// URLs in order.
pub async fn fetch_as_metadata(
    http: &reqwest::Client,
    issuer: &str,
) -> Result<(Resolved, Vec<String>), String> {
    let candidates = as_metadata_urls(issuer);
    if candidates.is_empty() {
        return Err(format!("invalid issuer URL {issuer:?}"));
    }
    let mut errors = Vec::new();
    let mut last_mismatch: Option<String> = None;
    for url in &candidates {
        match crate::http::get(
            http,
            url,
            &[("accept".to_string(), "application/json".to_string())],
        )
        .await
        {
            Ok(outcome) if outcome.status == 200 => {
                let value = match parse_json(&outcome) {
                    Ok(value) => value,
                    Err(error) => {
                        errors.push(format!("{url}: {error}"));
                        continue;
                    }
                };
                match parse_as_metadata(&value, issuer) {
                    Ok(resolved) => return Ok((resolved, candidates)),
                    Err(error) if error.contains("issuer mismatch") => {
                        last_mismatch = Some(error);
                    }
                    Err(error) => errors.push(format!("{url}: {error}")),
                }
            }
            Ok(outcome) => errors.push(format!("{url}: HTTP {}", outcome.status)),
            Err(error) => errors.push(error),
        }
    }
    if let Some(mismatch) = last_mismatch {
        return Err(mismatch);
    }
    Err(format!(
        "authorization server metadata not found for {issuer}: {}",
        errors.join("; ")
    ))
}

/// Resolves the flow's endpoints: descriptor static endpoints win; otherwise PRM → AS
/// metadata discovery from the declared `resource`.
pub async fn resolve(http: &reqwest::Client, block: &OauthBlock) -> Result<Resolved, String> {
    if let Some(token_endpoint) = block.token_endpoint.clone() {
        if !endpoint_url_ok(&token_endpoint) {
            return Err(format!(
                "descriptor token_endpoint must be an https URL, got {token_endpoint:?}"
            ));
        }
        for (key, endpoint) in [
            ("authorization_endpoint", &block.authorization_endpoint),
            ("issuer", &block.issuer),
            (
                "device_authorization_endpoint",
                &block.device_authorization_endpoint,
            ),
            ("revocation_endpoint", &block.revocation_endpoint),
            ("registration_endpoint", &block.registration_endpoint),
        ] {
            if let Some(endpoint) = endpoint.as_deref()
                && !endpoint.is_empty()
                && !endpoint_url_ok(endpoint)
            {
                return Err(format!(
                    "descriptor {key} must be an https URL, got {endpoint:?}"
                ));
            }
        }
        return Ok(Resolved {
            issuer: block.issuer.clone(),
            authorization_endpoint: block.authorization_endpoint.clone(),
            token_endpoint,
            device_authorization_endpoint: block.device_authorization_endpoint.clone(),
            revocation_endpoint: block.revocation_endpoint.clone(),
            registration_endpoint: block.registration_endpoint.clone(),
            iss_required: false,
            token_endpoint_auth_methods: None,
            discovered: false,
        });
    }
    let resource = block
        .resource
        .as_deref()
        .filter(|resource| !resource.is_empty())
        .ok_or_else(|| {
            "oauth block has no static endpoints and no resource for discovery".to_string()
        })?;
    if !endpoint_url_ok(resource) {
        return Err(format!(
            "oauth resource must be an https URL, got {resource:?}"
        ));
    }
    let servers = fetch_prm(http, resource).await?;
    let issuer = block
        .issuer
        .clone()
        .filter(|issuer| !issuer.is_empty())
        .unwrap_or_else(|| servers[0].clone());
    if !endpoint_url_ok(&issuer) {
        return Err(format!(
            "authorization server issuer must be an https URL, got {issuer:?}"
        ));
    }
    if !servers.iter().any(|server| server == &issuer) {
        return Err(format!(
            "configured issuer {issuer:?} is not listed in protected resource metadata authorization_servers"
        ));
    }
    let (resolved, _) = fetch_as_metadata(http, &issuer).await?;
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn well_known_urls_follow_rfc_order() {
        assert_eq!(
            prm_urls("https://mcp.example.test/mcp"),
            vec![
                "https://mcp.example.test/.well-known/oauth-protected-resource/mcp".to_string(),
                "https://mcp.example.test/.well-known/oauth-protected-resource".to_string(),
            ]
        );
        assert_eq!(
            as_metadata_urls("https://auth.example.test"),
            vec![
                "https://auth.example.test/.well-known/oauth-authorization-server".to_string(),
                "https://auth.example.test/.well-known/openid-configuration".to_string(),
            ]
        );
        assert_eq!(
            as_metadata_urls("https://example.test/tenant"),
            vec![
                "https://example.test/.well-known/oauth-authorization-server/tenant".to_string(),
                "https://example.test/.well-known/openid-configuration/tenant".to_string(),
                "https://example.test/tenant/.well-known/openid-configuration".to_string(),
            ]
        );
    }

    #[test]
    fn endpoint_urls_require_https_or_loopback() {
        assert!(endpoint_url_ok("https://auth.example.test/token"));
        assert!(endpoint_url_ok("http://127.0.0.1:8080/token"));
        assert!(endpoint_url_ok("http://localhost:8080/token"));
        assert!(!endpoint_url_ok("http://auth.example.test/token"));
        assert!(!endpoint_url_ok("https://auth.example.test/token#frag"));
        assert!(!endpoint_url_ok("not a url"));
    }

    #[test]
    fn resolves_static_endpoints_without_discovery() {
        let block = OauthBlock {
            name: "oauth".to_string(),
            flow: "authorization_code".to_string(),
            token_endpoint: Some("https://auth.example.test/token".to_string()),
            authorization_endpoint: Some("https://auth.example.test/authorize".to_string()),
            issuer: Some("https://auth.example.test".to_string()),
            ..OauthBlock::default()
        };
        let http = reqwest::Client::new();
        let resolved = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(resolve(&http, &block))
            .expect("static");
        assert!(!resolved.discovered);
        assert_eq!(
            resolved.issuer.as_deref(),
            Some("https://auth.example.test")
        );
        assert_eq!(resolved.token_endpoint, "https://auth.example.test/token");
    }
}
