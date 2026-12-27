//! Dynamic Client Registration (RFC 7591, D271): exact request body
//! `{"client_name":"atomic-router", …}`.

use serde_json::{Value, json};

/// Registers a client at `registration_endpoint` and returns its `client_id`; the
/// registered `token_endpoint_auth_method` matches the descriptor's `client_auth` (D300).
pub async fn register_client(
    http: &reqwest::Client,
    registration_endpoint: &str,
    redirect_uri: &str,
    scope: &str,
    client_auth: &str,
) -> Result<String, String> {
    let scope_field: String = scope.split_whitespace().collect::<Vec<_>>().join(" ");
    let token_endpoint_auth_method = match client_auth {
        "client_secret_post" => "client_secret_post",
        "client_secret_basic" => "client_secret_basic",
        _ => "none",
    };
    let body = json!({
        "client_name": "atomic-router",
        "redirect_uris": [redirect_uri],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": token_endpoint_auth_method,
        "scope": scope_field,
    });
    let outcome = crate::http::post_json(http, registration_endpoint, &body).await?;
    if outcome.status != 200 && outcome.status != 201 {
        return Err(format!(
            "client registration failed: HTTP {} {}",
            outcome.status,
            crate::flow::sanitize_error(&outcome.body_text())
        ));
    }
    let value: Value = serde_json::from_slice(&outcome.body)
        .map_err(|error| format!("client registration returned invalid JSON: {error}"))?;
    value
        .get("client_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .map(|id| {
            let mut id = id.to_string();
            if id.len() > 4096 {
                let mut end = 4096;
                while end > 0 && !id.is_char_boundary(end) {
                    end -= 1;
                }
                id.truncate(end);
            }
            id
        })
        .ok_or_else(|| "client registration response has no client_id".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn dcr_sends_the_exact_body_and_reads_client_id() {
        use axum::http::StatusCode;
        use axum::routing::post;
        use std::sync::{Arc, Mutex};

        #[derive(Clone)]
        struct Seen(Arc<Mutex<Option<Value>>>);
        let seen = Seen(Arc::new(Mutex::new(None)));
        let state = seen.clone();
        let app = axum::Router::new()
            .route(
                "/register",
                post(move |axum::Json(body): axum::Json<Value>| {
                    let state = state.clone();
                    async move {
                        *state.0.lock().unwrap() = Some(body);
                        (
                            StatusCode::CREATED,
                            axum::Json(json!({"client_id": "urn:client:1"})),
                        )
                    }
                }),
            )
            .with_state(());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        let id = register_client(
            &http,
            &format!("http://{addr}/register"),
            "http://127.0.0.1:8789/oauth/callback",
            "mail.read mail.send",
            "none",
        )
        .await
        .expect("registered");
        assert_eq!(id, "urn:client:1");
        let body = seen.0.lock().unwrap().clone().expect("body");
        assert_eq!(body["client_name"], "atomic-router");
        assert_eq!(
            body["redirect_uris"],
            json!(["http://127.0.0.1:8789/oauth/callback"])
        );
        assert_eq!(
            body["grant_types"],
            json!(["authorization_code", "refresh_token"])
        );
        assert_eq!(body["response_types"], json!(["code"]));
        assert_eq!(body["token_endpoint_auth_method"], "none");
        assert_eq!(body["scope"], "mail.read mail.send");
        server.abort();
    }

    #[tokio::test]
    async fn dcr_token_endpoint_auth_method_matches_client_auth() {
        use axum::http::StatusCode;
        use axum::routing::post;
        use std::sync::{Arc, Mutex};

        #[derive(Clone)]
        struct Seen(Arc<Mutex<Vec<Value>>>);
        let seen = Seen(Arc::new(Mutex::new(Vec::new())));
        let state = seen.clone();
        let app = axum::Router::new()
            .route(
                "/register",
                post(move |axum::Json(body): axum::Json<Value>| {
                    let state = state.clone();
                    async move {
                        state.0.lock().unwrap().push(body);
                        (
                            StatusCode::CREATED,
                            axum::Json(json!({"client_id": "urn:client:2"})),
                        )
                    }
                }),
            )
            .with_state(());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let http = reqwest::Client::new();
        for method in ["client_secret_post", "client_secret_basic", "none"] {
            register_client(
                &http,
                &format!("http://{addr}/register"),
                "http://127.0.0.1:8789/oauth/callback",
                "read",
                method,
            )
            .await
            .expect("registered");
        }
        let bodies = seen.0.lock().unwrap().clone();
        let methods: Vec<&str> = bodies
            .iter()
            .map(|body| body["token_endpoint_auth_method"].as_str().unwrap())
            .collect();
        assert_eq!(
            methods,
            vec!["client_secret_post", "client_secret_basic", "none"]
        );
        server.abort();
    }

    #[tokio::test]
    async fn dcr_error_status_is_mapped() {
        use axum::http::StatusCode;
        use axum::routing::post;
        let app = axum::Router::new().route(
            "/register",
            post(|| async { (StatusCode::BAD_REQUEST, "invalid_client_metadata") }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let http = reqwest::Client::new();
        let error = register_client(
            &http,
            &format!("http://{addr}/register"),
            "http://127.0.0.1/cb",
            "",
            "none",
        )
        .await
        .expect_err("failed");
        assert!(error.contains("HTTP 400"), "{error}");
        assert!(error.contains("invalid_client_metadata"), "{error}");
        server.abort();
    }
}
