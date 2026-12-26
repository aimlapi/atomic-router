//! Bounded, no-redirect, 15 s-timeout HTTP calls for the OAuth manager (D271).

use crate::flow::{HTTP_BODY_CAP, HTTP_TIMEOUT};

/// One HTTP response: status + body bytes (never larger than [`HTTP_BODY_CAP`]).
#[derive(Debug, Clone)]
pub struct HttpOutcome {
    pub status: u16,
    pub body: Vec<u8>,
}

impl HttpOutcome {
    pub fn body_text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// Sends one request with the OAuth manager's fixed timeout and body cap. No redirects are
/// followed (the client carries `Policy::none()`).
pub async fn send(
    http: &reqwest::Client,
    method: reqwest::Method,
    url: &str,
    headers: &[(String, String)],
    body: Option<Vec<u8>>,
) -> Result<HttpOutcome, String> {
    let mut request = http.request(method, url).timeout(HTTP_TIMEOUT);
    for (name, value) in headers {
        request = request.header(name.as_str(), value.as_str());
    }
    if let Some(body) = body {
        request = request.body(body);
    }
    let response = tokio::time::timeout(HTTP_TIMEOUT, request.send())
        .await
        .map_err(|_| format!("{url}: timed out after {}s", HTTP_TIMEOUT.as_secs()))?
        .map_err(|error| format!("{url}: {error}"))?;
    let status = response.status().as_u16();
    let mut response = response;
    let mut body: Vec<u8> = Vec::new();
    loop {
        let chunk = tokio::time::timeout(HTTP_TIMEOUT, response.chunk())
            .await
            .map_err(|_| format!("{url}: body timed out"))?
            .map_err(|error| format!("{url}: {error}"))?;
        let Some(chunk) = chunk else {
            break;
        };
        if body.len() + chunk.len() > HTTP_BODY_CAP {
            return Err(format!(
                "{url}: response body exceeds {HTTP_BODY_CAP} bytes"
            ));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(HttpOutcome { status, body })
}

pub async fn get(
    http: &reqwest::Client,
    url: &str,
    headers: &[(String, String)],
) -> Result<HttpOutcome, String> {
    send(http, reqwest::Method::GET, url, headers, None).await
}

pub async fn post_json(
    http: &reqwest::Client,
    url: &str,
    body: &serde_json::Value,
) -> Result<HttpOutcome, String> {
    let headers = vec![
        ("accept".to_string(), "application/json".to_string()),
        ("content-type".to_string(), "application/json".to_string()),
    ];
    let bytes = serde_json::to_vec(body).map_err(|error| error.to_string())?;
    send(http, reqwest::Method::POST, url, &headers, Some(bytes)).await
}

pub async fn post_form(
    http: &reqwest::Client,
    url: &str,
    form: &[(String, String)],
    extra_headers: &[(String, String)],
) -> Result<HttpOutcome, String> {
    let mut headers = vec![
        ("accept".to_string(), "application/json".to_string()),
        (
            "content-type".to_string(),
            "application/x-www-form-urlencoded".to_string(),
        ),
    ];
    headers.extend_from_slice(extra_headers);
    let body = crate::flow::encode_form(form).into_bytes();
    send(http, reqwest::Method::POST, url, &headers, Some(body)).await
}
