//! P24 admin analytics (D251): REST `GET /api/v1/admin/analytics` JSON, REST ↔ MCP
//! `admin_analytics_query` parity, CSV export (content type, disposition, CRLF header,
//! Accept guard, format precedence), bearer auth and invalid-argument 400 errors.

mod harness;
mod support;

use std::time::{Duration, Instant};

use atomic_router_shared::price::{Price, PriceRule, sort_price};
use harness::Harness;
use serde_json::{Value, json};

const API_KEY: &str = "test-key";

fn pid(id: &str) -> String {
    let mut out = String::new();
    for byte in id.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

async fn admin_response(
    h: &Harness,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
) -> reqwest::Response {
    let mut request = reqwest::Client::new()
        .request(method, h.admin_url(&format!("/api/v1/admin{path}")))
        .bearer_auth(&h.admin_token);
    if let Some(body) = body {
        request = request.json(&body);
    }
    request.send().await.expect("admin request")
}

async fn admin_request(
    h: &Harness,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
) -> (u16, Value) {
    let response = admin_response(h, method, path, body).await;
    let status = response.status().as_u16();
    let body = response.json::<Value>().await.unwrap_or(Value::Null);
    (status, body)
}

fn mcp_meta() -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
    })
}

fn parse_jsonrpc(text: &str) -> Value {
    let trimmed = text.trim();
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        return serde_json::from_str(trimmed).expect("JSON-RPC body is JSON");
    }
    let data = trimmed
        .lines()
        .filter_map(|line| line.strip_prefix("data: "))
        .find(|line| !line.trim().is_empty())
        .expect("SSE frame with data");
    serde_json::from_str(data).expect("SSE data is JSON")
}

async fn mcp_call(h: &Harness, name: &str, arguments: Value) -> Value {
    let response = reqwest::Client::new()
        .post(h.mcp_url("/mcp"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .header("MCP-Protocol-Version", "2026-07-28")
        .header("Mcp-Method", "tools/call")
        .header("Mcp-Name", name)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": name, "arguments": arguments, "_meta": mcp_meta() },
        }))
        .send()
        .await
        .expect("mcp request");
    assert_eq!(response.status().as_u16(), 200);
    parse_jsonrpc(&response.text().await.expect("mcp body"))
}

async fn install_plugin(h: &Harness, name: &str, upstream_id: &str) -> String {
    let wasm = support::test_plugin_wasm_bytes();
    let path = h.home.path().join(format!("{name}.wasm"));
    std::fs::write(&path, wasm).expect("write plugin copy");
    let base = support::base(upstream_id);
    let (status, body) = admin_request(
        h,
        reqwest::Method::POST,
        "/plugins",
        Some(json!({
            "source": path.to_string_lossy(),
            "settings": { "upstream_url": base },
        })),
    )
    .await;
    assert_eq!(status, 200, "install {name} failed: {body}");
    let id = body["id"].as_str().unwrap().to_string();
    for (name, value) in [("api_key", json!(API_KEY)), ("behavior", json!("ok"))] {
        let (status, body) = admin_request(
            h,
            reqwest::Method::PUT,
            &format!("/settings/{}/{}", pid(&id), name),
            Some(json!({ "value": value })),
        )
        .await;
        assert_eq!(status, 200, "set {name} failed: {body}");
    }
    let price = Price {
        currency: "USD".to_string(),
        rules: vec![
            PriceRule {
                measure: "input_tokens".to_string(),
                rate: 1.0,
                per: 1_000_000.0,
            },
            PriceRule {
                measure: "output_tokens".to_string(),
                rate: 1.0,
                per: 1_000_000.0,
            },
        ],
    };
    let expected = sort_price("chat".parse().unwrap(), &price);
    let (status, body) = admin_request(
        h,
        reqwest::Method::PUT,
        &format!("/models/{}/chat/test-chat/price", pid(&id)),
        Some(json!({ "price": price })),
    )
    .await;
    assert_eq!(status, 200, "set price failed: {body}");
    assert!((body["sort_price"].as_f64().unwrap() - expected).abs() < 1e-12);
    id
}

async fn make_chat_request(h: &Harness) -> String {
    let response = reqwest::Client::new()
        .post(h.data_url("/v1/chat/completions"))
        .json(&json!({
            "model": "test-chat",
            "messages": [{"role": "user", "content": "hi"}],
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    response
        .headers()
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .expect("X-Request-Id")
        .to_string()
}

async fn wait_for_analytics(h: &Harness) -> Value {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (status, body) =
            admin_request(h, reqwest::Method::GET, "/analytics?range=24h", None).await;
        assert_eq!(status, 200, "{body}");
        if body["totals"]["requests"].as_i64().unwrap_or(0) >= 1 {
            return body;
        }
        assert!(
            Instant::now() < deadline,
            "analytics totals never reflected the request: {body}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn p24_analytics_empty_returns_no_synthetic_row() {
    let h = Harness::start();
    let (status, body) = admin_request(
        &h,
        reqwest::Method::GET,
        "/analytics?range=24h&bucket=none",
        None,
    )
    .await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["totals"]["requests"], 0, "{body}");
    assert_eq!(body["rows"], json!([]), "{body}");
    assert_eq!(body["row_count"], 0, "{body}");
    let (status, attempts) = admin_request(
        &h,
        reqwest::Method::GET,
        "/analytics?source=attempts&range=24h",
        None,
    )
    .await;
    assert_eq!(status, 200, "{attempts}");
    assert_eq!(attempts["totals"]["attempts"], 0, "{attempts}");
    assert_eq!(attempts["rows"], json!([]), "{attempts}");
    // CSV has the header and no zero row.
    let response = admin_response(
        &h,
        reqwest::Method::GET,
        "/analytics?range=24h&format=csv",
        None,
    )
    .await;
    let text = response.text().await.unwrap();
    assert_eq!(text.lines().count(), 1, "{text:?}");
    assert!(text.ends_with("\r\n"), "{text:?}");
}

#[tokio::test]
async fn p24_analytics_rest_json_mcp_parity_and_csv() {
    let h = Harness::start();
    let plugin = install_plugin(&h, "alpha", "an-alpha").await;
    let _request_id = make_chat_request(&h).await;

    // Plain requests query (no group_by, no percentiles): flat totals + one row.
    let base = wait_for_analytics(&h).await;
    assert_eq!(base["source"], "requests", "{base}");
    assert!(base["from"].is_string() && base["to"].is_string(), "{base}");
    assert!(base["from_ms"].is_i64() && base["to_ms"].is_i64(), "{base}");
    assert_eq!(base["bucket"], "none", "{base}");
    assert_eq!(base["group_by"], json!([]));
    assert_eq!(base["currency"], "USD");
    assert_eq!(base["totals"]["requests"], 1, "{base}");
    assert_eq!(base["totals"]["errors"], 0, "{base}");
    assert_eq!(base["row_count"], base["rows"].as_array().unwrap().len());
    assert_eq!(base["truncated"], false, "{base}");
    assert!(base["generated_at"].is_string(), "{base}");
    assert!(base["totals"]["cost_usd"].as_f64().unwrap() > 0.0, "{base}");
    assert!(base["totals"]["latency_ms_avg"].is_number(), "{base}");
    assert!(base["totals"]["latency_ms_max"].is_i64(), "{base}");
    assert!(
        base["totals"].get("latency_ms_p50").is_none(),
        "percentiles are opt-in: {base}"
    );
    let (status, grouped_plain) = admin_request(
        &h,
        reqwest::Method::GET,
        "/analytics?range=24h&group_by=model",
        None,
    )
    .await;
    assert_eq!(status, 200, "{grouped_plain}");
    assert!(
        grouped_plain["rows"][0].get("latency_ms_p50").is_none(),
        "percentiles absent on rows too: {grouped_plain}"
    );

    // Grouped + bucketed + percentiles query; REST and MCP return the same JSON (fixed
    // from/to so the half-open range does not drift between the two calls).
    // Percentiles scan a bounded 30-day raw window ending at `to` (M3), so use a window
    // around the request just made; fixed values keep REST and MCP identical.
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let from = (now_ms - 3_600_000).to_string();
    let to = (now_ms + 3_600_000).to_string();
    let query =
        format!("from={from}&to={to}&bucket=hour&group_by=model&percentiles=p50,p95&limit=10");
    let (status, grouped) = admin_request(
        &h,
        reqwest::Method::GET,
        &format!("/analytics?{query}"),
        None,
    )
    .await;
    assert_eq!(status, 200, "{grouped}");
    assert_eq!(grouped["bucket"], "hour", "{grouped}");
    assert_eq!(grouped["group_by"], json!(["model"]));
    assert_eq!(grouped["totals"]["requests"], 1, "{grouped}");
    assert!(grouped["totals"]["latency_ms_p50"].is_number(), "{grouped}");
    assert!(grouped["totals"]["latency_ms_p95"].is_number(), "{grouped}");
    let rows = grouped["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{grouped}");
    assert_eq!(rows[0]["model"], "test-chat", "{grouped}");
    let bucket = rows[0]["bucket_start"].as_str().unwrap();
    assert!(
        bucket.ends_with(":00:00.000Z") && bucket.len() == 24,
        "hour bucket ISO-8601: {bucket}"
    );
    assert!(rows[0]["latency_ms_p50"].is_number(), "{grouped}");
    assert!(rows[0]["latency_ms_p95"].is_number(), "{grouped}");

    let via_mcp = mcp_call(
        &h,
        "admin_analytics_query",
        json!({
            "from": from,
            "to": to,
            "bucket": "hour",
            "group_by": "model",
            "percentiles": "p50,p95",
            "limit": 10,
        }),
    )
    .await;
    assert_eq!(via_mcp["result"]["isError"], false, "{via_mcp}");
    let mcp_json: Value = serde_json::from_str(
        via_mcp["result"]["content"][0]["text"]
            .as_str()
            .expect("mcp text"),
    )
    .expect("mcp JSON");
    let mut a = grouped.clone();
    let mut b = mcp_json.clone();
    a.as_object_mut().unwrap().remove("generated_at");
    b.as_object_mut().unwrap().remove("generated_at");
    assert_eq!(a, b, "REST ↔ MCP parity");

    // Attempts source: adds `attempts`, groups by plugin_id.
    let (status, attempts) = admin_request(
        &h,
        reqwest::Method::GET,
        "/analytics?source=attempts&range=24h&group_by=plugin_id",
        None,
    )
    .await;
    assert_eq!(status, 200, "{attempts}");
    assert_eq!(attempts["source"], "attempts", "{attempts}");
    assert_eq!(attempts["group_by"], json!(["plugin_id"]));
    assert_eq!(attempts["totals"]["attempts"], 1, "{attempts}");
    assert_eq!(attempts["totals"]["requests"], 1, "{attempts}");
    assert_eq!(
        attempts["rows"][0]["plugin_id"],
        plugin.as_str(),
        "{attempts}"
    );
    assert_eq!(attempts["rows"][0]["attempts"], 1, "{attempts}");

    // CSV via ?format=csv.
    let response = admin_response(
        &h,
        reqwest::Method::GET,
        "/analytics?range=24h&group_by=model&format=csv",
        None,
    )
    .await;
    assert_eq!(response.status().as_u16(), 200);
    let headers = response.headers().clone();
    assert_eq!(
        headers
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or(""),
        "text/csv; charset=utf-8"
    );
    assert_eq!(
        headers
            .get("content-disposition")
            .and_then(|v| v.to_str().ok())
            .unwrap_or(""),
        "attachment; filename=\"analytics.csv\""
    );
    let csv = response.text().await.unwrap();
    assert!(csv.ends_with("\r\n"), "{csv:?}");
    let mut lines = csv.split("\r\n");
    assert_eq!(
        lines.next().unwrap(),
        "bucket_start,model,requests,errors,error_rate,tokens_in,tokens_out,cached_tokens_in,cost_usd,latency_ms_avg,latency_ms_max"
    );
    let row = lines.next().unwrap();
    assert!(row.contains(",test-chat,1,"), "{row:?}");
    assert!(!csv.contains('\n') || csv.contains("\r\n"), "{csv:?}");

    // Accept: text/csv also exports CSV; format=json overrides Accept and returns JSON.
    let response = reqwest::Client::new()
        .get(h.admin_url("/api/v1/admin/analytics?range=24h"))
        .bearer_auth(&h.admin_token)
        .header("Accept", "text/csv")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 200);
    assert_eq!(
        response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("text/csv; charset=utf-8")
    );
    let (status, json_body) = admin_request(
        &h,
        reqwest::Method::GET,
        "/analytics?range=24h&format=json",
        None,
    )
    .await;
    assert_eq!(status, 200, "{json_body}");
    assert_eq!(json_body["source"], "requests");
}

#[tokio::test]
async fn p24_analytics_auth_and_invalid_args() {
    let h = Harness::start();
    let _ = install_plugin(&h, "alpha", "an-invalid").await;
    let _ = make_chat_request(&h).await;
    let _ = wait_for_analytics(&h).await;

    // 401 without the admin bearer token.
    let response = reqwest::Client::new()
        .get(h.admin_url("/api/v1/admin/analytics"))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 401);

    // Invalid arguments → 400 invalid_request with details.field.
    for (path, field) in [
        ("/analytics?group_by=model,kind,status", "group_by"),
        ("/analytics?group_by=nope", "group_by"),
        ("/analytics?bucket=minute", "bucket"),
        ("/analytics?source=nope", "source"),
        ("/analytics?limit=0", "limit"),
        ("/analytics?limit=501", "limit"),
        ("/analytics?from=not-a-time", "from"),
        ("/analytics?range=99d", "range"),
        ("/analytics?order_by=nope", "order_by"),
        ("/analytics?order=up", "order"),
        ("/analytics?percentiles=p42", "percentiles"),
        ("/analytics?source=attempts&percentiles=p50", "percentiles"),
        ("/analytics?source=attempts&group_by=model", "group_by"),
        ("/analytics?source=requests&group_by=plugin_id", "group_by"),
        (
            "/analytics?model=test-chat&source=attempts&group_by=plugin_id",
            "model",
        ),
        ("/analytics?format=yaml", "format"),
        ("/analytics?format=csv&bucket=minute", "bucket"),
    ] {
        let response = admin_response(&h, reqwest::Method::GET, path, None).await;
        let status = response.status().as_u16();
        let body: Value = response.json().await.unwrap_or(Value::Null);
        assert_eq!(status, 400, "{path}: {body}");
        assert_eq!(body["error"]["code"], "invalid_request", "{path}: {body}");
        assert_eq!(body["error"]["details"]["field"], field, "{path}: {body}");
    }

    // MCP: the same invalid args map to a tool error envelope carrying details.field.
    let via_mcp = mcp_call(
        &h,
        "admin_analytics_query",
        json!({ "group_by": "model,kind,status" }),
    )
    .await;
    assert_eq!(via_mcp["result"]["isError"], true, "{via_mcp}");
    let error: Value = serde_json::from_str(
        via_mcp["result"]["content"][0]["text"]
            .as_str()
            .expect("mcp error text"),
    )
    .unwrap();
    assert_eq!(error["error"]["code"], "invalid_request", "{error}");
    assert_eq!(error["error"]["details"]["field"], "group_by", "{error}");
}

#[tokio::test]
async fn p24_mcp_accepts_json_arrays_for_list_args_and_errors_field() {
    let h = Harness::start();
    let _ = install_plugin(&h, "alpha", "an-arrays").await;
    let _ = make_chat_request(&h).await;
    let _ = wait_for_analytics(&h).await;

    let via_mcp = mcp_call(
        &h,
        "admin_analytics_query",
        json!({
            "source": "requests",
            "range": "24h",
            "bucket": "day",
            "group_by": ["model"],
            "model": ["test-chat"],
            "status": ["ok"],
            "kind": ["chat"],
            "wire_format": ["openai_chat"],
            "percentiles": ["p50", "p95"],
        }),
    )
    .await;
    assert_eq!(via_mcp["result"]["isError"], false, "{via_mcp}");
    let value: Value = serde_json::from_str(
        via_mcp["result"]["content"][0]["text"]
            .as_str()
            .expect("mcp text"),
    )
    .unwrap();
    assert_eq!(value["group_by"], json!(["model"]), "{value}");
    assert_eq!(value["totals"]["requests"], 1, "{value}");
    assert!(value["totals"]["latency_ms_p50"].is_number(), "{value}");

    // Array form on attempts filters too.
    let attempts = mcp_call(
        &h,
        "admin_analytics_query",
        json!({
            "source": "attempts",
            "range": "24h",
            "group_by": ["plugin_id", "entry"],
            "plugin_id": ["local:alpha"],
            "entry": [],
            "request_kind": ["chat"],
        }),
    )
    .await;
    assert_eq!(attempts["result"]["isError"], false, "{attempts}");

    // Invalid list type → invalid_request with details.field.
    let bad = mcp_call(&h, "admin_analytics_query", json!({ "group_by": 123 })).await;
    assert_eq!(bad["result"]["isError"], true, "{bad}");
    let error: Value = serde_json::from_str(
        bad["result"]["content"][0]["text"]
            .as_str()
            .expect("mcp error text"),
    )
    .unwrap();
    assert_eq!(error["error"]["code"], "invalid_request", "{error}");
    assert_eq!(error["error"]["details"]["field"], "group_by", "{error}");
}
