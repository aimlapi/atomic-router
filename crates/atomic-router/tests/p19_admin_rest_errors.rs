//! P19 (F6): admin REST error contract — 405 on a known path with the wrong method, 404
//! unknown paths, invalid JSON bodies, wrong JSON types, bool/int query coercion, missing
//! required arguments, malformed percent escapes, and the 409 ambiguous plugin short
//! reference (D203).

mod harness;
mod support;

use harness::Harness;
use serde_json::{Value, json};

async fn admin_request(
    h: &Harness,
    method: reqwest::Method,
    path: &str,
    body: Option<&str>,
) -> (u16, Value) {
    let client = reqwest::Client::new();
    let mut request = client
        .request(method, h.admin_url(&format!("/api/v1/admin{path}")))
        .bearer_auth(&h.admin_token);
    if let Some(body) = body {
        request = request
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .body(body.to_string());
    }
    let response = request.send().await.expect("admin request");
    let status = response.status().as_u16();
    let text = response.text().await.expect("admin body");
    let json = serde_json::from_str(&text)
        .unwrap_or_else(|_| panic!("admin response is not JSON ({status}): {text:?}"));
    (status, json)
}

fn assert_error<'a>(status: u16, body: &'a Value, expected_status: u16, code: &str) -> &'a Value {
    assert_eq!(status, expected_status, "{body}");
    assert_eq!(body["error"]["code"], code, "{body}");
    assert!(body["error"]["message"].is_string(), "{body}");
    &body["error"]
}

#[tokio::test]
async fn p19_admin_method_not_allowed_and_unknown_path() {
    let h = Harness::start();
    for method in [reqwest::Method::PATCH, reqwest::Method::PUT] {
        let (status, body) = admin_request(&h, method, "/plugins", None).await;
        let error = assert_error(status, &body, 405, "method_not_allowed");
        assert!(error["message"].as_str().unwrap().contains("not allowed"));
    }
    let (status, body) = admin_request(&h, reqwest::Method::PUT, "/plugins/foo", None).await;
    assert_error(status, &body, 405, "method_not_allowed");
    let (status, body) =
        admin_request(&h, reqwest::Method::GET, "/plugins/foo/refresh", None).await;
    assert_error(status, &body, 405, "method_not_allowed");
    let (status, body) = admin_request(&h, reqwest::Method::GET, "/nope", None).await;
    assert_error(status, &body, 404, "not_found");
    let (status, body) = admin_request(&h, reqwest::Method::GET, "/plugins/foo/bar", None).await;
    assert_error(status, &body, 404, "not_found");
}

#[tokio::test]
async fn p19_admin_invalid_json_and_wrong_types_and_missing_args() {
    let h = Harness::start();

    // Malformed JSON body with the right Content-Type.
    let (status, body) = admin_request(&h, reqwest::Method::POST, "/plugins", Some("{bad")).await;
    let error = assert_error(status, &body, 400, "invalid_request");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("not valid JSON"),
        "{body}"
    );

    // Missing required body field.
    let (status, body) = admin_request(&h, reqwest::Method::POST, "/plugins", Some("{}")).await;
    let error = assert_error(status, &body, 400, "invalid_request");
    assert_eq!(error["details"]["field"], "source");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("missing body field"),
        "{body}"
    );

    // Wrong JSON types for body fields → invalid admin arguments (400), not 500.
    for payload in [
        json!({"source": 123}),
        json!({"source": "x", "settings": 7}),
        json!({"source": "x", "settings": {"upstream_url": 1}}),
    ] {
        let (status, body) = admin_request(
            &h,
            reqwest::Method::POST,
            "/plugins",
            Some(&payload.to_string()),
        )
        .await;
        let error = assert_error(status, &body, 400, "invalid_request");
        assert!(
            error["message"]
                .as_str()
                .unwrap()
                .contains("invalid admin request"),
            "{payload}: {body}"
        );
    }

    // JSON body of the wrong top-level shape (array, not object) still fails cleanly.
    let (status, body) = admin_request(&h, reqwest::Method::POST, "/plugins", Some("[1,2]")).await;
    assert_error(status, &body, 400, "invalid_request");

    // Query bool coercion: non-boolean reveal/force.
    let (status, body) =
        admin_request(&h, reqwest::Method::GET, "/settings?reveal=yes", None).await;
    let error = assert_error(status, &body, 400, "invalid_request");
    assert_eq!(error["details"]["field"], "reveal");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("must be a boolean"),
        "{body}"
    );
    let (status, body) =
        admin_request(&h, reqwest::Method::GET, "/settings?reveal=TRUE", None).await;
    assert_error(status, &body, 400, "invalid_request");
    let (status, body) = admin_request(
        &h,
        reqwest::Method::DELETE,
        "/plugins/anything?force=yes",
        None,
    )
    .await;
    let error = assert_error(status, &body, 400, "invalid_request");
    assert_eq!(error["details"]["field"], "force");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("must be a boolean"),
        "{body}"
    );

    // Query integer coercion.
    let (status, body) = admin_request(
        &h,
        reqwest::Method::GET,
        "/tools/search?q=x&limit=2.5",
        None,
    )
    .await;
    let error = assert_error(status, &body, 400, "invalid_request");
    assert_eq!(error["details"]["field"], "limit");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("must be an integer"),
        "{body}"
    );

    // Missing required query parameter.
    let (status, body) = admin_request(&h, reqwest::Method::GET, "/tools/search", None).await;
    let error = assert_error(status, &body, 400, "invalid_request");
    assert_eq!(error["details"]["field"], "q");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("missing query parameter"),
        "{body}"
    );

    // Missing required body field on a path op.
    let (status, body) =
        admin_request(&h, reqwest::Method::PUT, "/aliases/some-alias", Some("{}")).await;
    let error = assert_error(status, &body, 400, "invalid_request");
    assert_eq!(error["details"]["field"], "target");
}

#[tokio::test]
async fn p19_admin_query_percent_decoding_valid_and_malformed() {
    let h = Harness::start();
    // `+` decodes to a space in a query value; the search still answers 200.
    let (status, body) =
        admin_request(&h, reqwest::Method::GET, "/tools/search?q=echo+image", None).await;
    assert_eq!(status, 200, "{body}");
    assert!(body["items"].is_array(), "{body}");

    // Malformed escapes decode literally (no panic, no 500): `%ZZ` and a trailing `%`.
    for literal in ["bad%ZZ", "trail%"] {
        let (status, body) = admin_request(
            &h,
            reqwest::Method::GET,
            &format!("/plugins/{literal}"),
            None,
        )
        .await;
        let error = assert_error(status, &body, 404, "not_found");
        assert_eq!(error["details"]["id"], literal, "{body}");
    }
    // Valid escapes decode in path segments: a plugin id with `/` written as `%2F` is one
    // segment, so the lookup resolves the full id `local:slash/test`.
    let (status, body) = admin_request(
        &h,
        reqwest::Method::GET,
        "/plugins/local%3Aslash%2Ftest",
        None,
    )
    .await;
    let error = assert_error(status, &body, 404, "not_found");
    assert_eq!(error["details"]["id"], "local:slash/test", "{body}");
}

#[tokio::test]
async fn p19_admin_ambiguous_plugin_short_reference_is_409_with_candidates() {
    let base = support::base_url();
    let h = Harness::start_with_env("", &[("ATOMIC_ROUTER_GITHUB_BASE_URL", base.as_str())]);
    let wasm = support::test_plugin_wasm_bytes();
    // Local plugin whose asset stem is `atomic_router_provider_fal` (short name
    // `atomic_router_provider_fal`).
    let local_dir = h.home.path().join("local");
    std::fs::create_dir_all(&local_dir).unwrap();
    let local_path = local_dir.join("atomic_router_provider_fal.wasm");
    std::fs::write(&local_path, &wasm).unwrap();
    let (status, body) = admin_request(
        &h,
        reqwest::Method::POST,
        "/plugins",
        Some(
            &json!({
                "source": local_path.to_string_lossy(),
                "settings": {"upstream_url": support::base("p19local")}
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let local_slug = body["slug"].as_str().unwrap().to_string();
    // GitHub plugin with the same asset stem (short name `fal`).
    let (status, body) = admin_request(
        &h,
        reqwest::Method::POST,
        "/plugins",
        Some(
            &json!({
                "source": "github:org/repo:v1:atomic_router_provider_fal.wasm",
                "settings": {"upstream_url": support::base("p19github")}
            })
            .to_string(),
        ),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let github_slug = body["slug"].as_str().unwrap().to_string();
    assert_ne!(local_slug, github_slug);

    // The shared asset stem matches both plugins → 409 conflict with both candidates.
    let (status, body) = admin_request(
        &h,
        reqwest::Method::GET,
        "/plugins/atomic_router_provider_fal",
        None,
    )
    .await;
    let error = assert_error(status, &body, 409, "conflict");
    assert!(
        error["message"].as_str().unwrap().contains("ambiguous"),
        "{body}"
    );
    let mut candidates: Vec<&str> = error["details"]["candidates"]
        .as_array()
        .expect("409 details.candidates")
        .iter()
        .map(|value| value.as_str().unwrap())
        .collect();
    candidates.sort();
    assert_eq!(candidates, vec!["atomic_router_provider_fal", "fal"]);

    // Both short names collide (local short name is the asset stem, GitHub short name is
    // `fal`, and `fal` also matches the local asset stem after the provider prefix).
    for reference in ["fal", "atomic_router_provider_fal"] {
        let (status, body) = admin_request(
            &h,
            reqwest::Method::GET,
            &format!("/plugins/{reference}"),
            None,
        )
        .await;
        assert_eq!(status, 409, "{reference}: {body}");
        assert_eq!(body["error"]["code"], "conflict");
        // D245: remove resolves short references the same way — ambiguous is 409.
        let (status, body) = admin_request(
            &h,
            reqwest::Method::DELETE,
            &format!("/plugins/{reference}"),
            None,
        )
        .await;
        assert_eq!(status, 409, "DELETE {reference}: {body}");
        assert_eq!(body["error"]["code"], "conflict");
        let mut candidates: Vec<&str> = body["error"]["details"]["candidates"]
            .as_array()
            .expect("409 details.candidates")
            .iter()
            .map(|value| value.as_str().unwrap())
            .collect();
        candidates.sort();
        assert_eq!(candidates, vec!["atomic_router_provider_fal", "fal"]);
    }
    // Exact slugs and keys are unambiguous.
    for (path, slug) in [
        (format!("/plugins/{local_slug}"), &local_slug),
        (format!("/plugins/{github_slug}"), &github_slug),
        (
            "/plugins/local%3Aatomic_router_provider_fal".to_string(),
            &local_slug,
        ),
        (
            "/plugins/github%3Aorg%2Frepo%3Av1%3Aatomic_router_provider_fal.wasm".to_string(),
            &github_slug,
        ),
    ] {
        let (status, body) = admin_request(&h, reqwest::Method::GET, &path, None).await;
        assert_eq!(status, 200, "{path}: {body}");
        assert_eq!(body["plugin"]["slug"], slug.as_str());
    }
    // Exact slug remove still works.
    let (status, body) = admin_request(
        &h,
        reqwest::Method::DELETE,
        &format!("/plugins/{local_slug}"),
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body, json!({"removed": true}));
}
