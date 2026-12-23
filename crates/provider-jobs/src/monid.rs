//! Monid wire for the Jobs API: `POST /v1/run` + `GET /v1/runs/{runId}`.
//!
//! Monid error envelopes `{code, message, errorCode}` map to `provider-error {status,
//! code, message}`; a run body wins on any HTTP status (a synchronous run mirrors the
//! provider's own HTTP status); `BLOCKED` is 402 `blocked`; cost is read from
//! `cost.value`, else `billing.reportedCost` (`MICRO_DOLLAR` / 1e6), else 0 for a free
//! priced endpoint.

use atomic_router_provider_sdk::atomic_router::provider::host_api;
use serde_json::{Map, Value, json};

use crate::{ProviderError, percent_encode, provider_error, truncate};

/// Label sent on every Monid run (`RunRequest.tag`) for grouping (`GET /v1/runs?tag=`).
pub(crate) const RUN_TAG: &str = "atomic-router-jobs";
/// Poll budget for an async (202 / pending) Monid run inside the host `tool_run_ms` 60 s.
pub(crate) const POLL_BUDGET_MS: u64 = 45_000;
pub(crate) const POLL_START_MS: u64 = 1_000;
pub(crate) const POLL_MAX_MS: u64 = 2_000;

pub(crate) fn api_url(base_url: &str, path: &str) -> String {
    format!(
        "{}/{}",
        base_url.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

pub(crate) fn json_post_request(
    url: String,
    api_key: &str,
    body: &Value,
) -> Result<host_api::HttpRequest, ProviderError> {
    let bytes = serde_json::to_vec(body)
        .map_err(|error| provider_error(500, "internal", format!("serialize request: {error}")))?;
    Ok(host_api::HttpRequest {
        method: "POST".to_string(),
        url,
        headers: vec![
            ("authorization".to_string(), format!("Bearer {api_key}")),
            ("accept".to_string(), "application/json".to_string()),
            ("content-type".to_string(), "application/json".to_string()),
        ],
        body: Some(bytes),
    })
}

pub(crate) fn get_request(url: String, api_key: &str) -> host_api::HttpRequest {
    host_api::HttpRequest {
        method: "GET".to_string(),
        url,
        headers: vec![
            ("authorization".to_string(), format!("Bearer {api_key}")),
            ("accept".to_string(), "application/json".to_string()),
        ],
        body: None,
    }
}

fn round_cost(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}

/// `POST /v1/run` body for a synchronous-or-polled queryParams endpoint.
pub(crate) fn run_body(
    provider: &str,
    endpoint: &str,
    query_params: Value,
    max_cost_usd: f64,
) -> Value {
    json!({
        "provider": provider,
        "endpoint": endpoint,
        "input": {"queryParams": query_params},
        "maxCost": round_cost(max_cost_usd),
        "tag": RUN_TAG,
    })
}

pub(crate) fn run_request(
    base_url: &str,
    api_key: &str,
    body: &Value,
) -> Result<host_api::HttpRequest, ProviderError> {
    json_post_request(api_url(base_url, "/v1/run"), api_key, body)
}

pub(crate) fn run_get_url(base_url: &str, run_id: &str) -> String {
    api_url(base_url, &format!("/v1/runs/{}", percent_encode(run_id)))
}

pub(crate) fn run_get_request(
    base_url: &str,
    api_key: &str,
    run_id: &str,
) -> host_api::HttpRequest {
    get_request(run_get_url(base_url, run_id), api_key)
}

fn is_run_object(value: &Value) -> bool {
    value
        .get("runId")
        .and_then(Value::as_str)
        .is_some_and(|run_id| !run_id.is_empty())
        && value
            .get("status")
            .and_then(Value::as_str)
            .is_some_and(|status| !status.is_empty())
}

pub(crate) fn is_error_envelope(value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    object
        .get("errorCode")
        .and_then(Value::as_str)
        .is_some_and(|code| !code.is_empty())
        || (object.get("code").is_some_and(Value::is_number)
            && object.get("message").and_then(Value::as_str).is_some())
}

/// Monid error envelope `{code, message, errorCode, hints?}` → `provider-error`: status =
/// body `code` (when 100–599, else the HTTP status), code = `errorCode` (else
/// `upstream_error`), message truncated at 500 chars.
pub(crate) fn monid_error(http_status: u16, value: &Value) -> ProviderError {
    let object = value.as_object();
    let body_status = object
        .and_then(|object| object.get("code"))
        .and_then(Value::as_u64)
        .filter(|code| (100..=599).contains(code))
        .map(|code| code as u16);
    let status = body_status.unwrap_or(http_status);
    let code = object
        .and_then(|object| object.get("errorCode"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|code| !code.is_empty())
        .unwrap_or("upstream_error")
        .to_string();
    let message = object
        .and_then(|object| object.get("message"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|message| !message.is_empty())
        .map(|message| truncate(message, 500))
        .unwrap_or_else(|| format!("Monid returned HTTP {http_status}"));
    ProviderError {
        status,
        code,
        message,
    }
}

pub(crate) fn upstream_http_error(status: u16, body: &[u8]) -> ProviderError {
    if let Ok(value) = serde_json::from_slice::<Value>(body)
        && is_error_envelope(&value)
    {
        return monid_error(status, &value);
    }
    let text = String::from_utf8_lossy(body).trim().to_string();
    let message = if text.is_empty() {
        format!("Monid returned HTTP {status}")
    } else {
        truncate(&text, 500)
    };
    provider_error(status, "upstream_error", message)
}

/// Parse a `/v1/run` response: a run body wins on any HTTP status; an error envelope maps
/// to `provider-error`; a 2xx non-JSON body is 502.
pub(crate) fn parse_run_response(status: u16, body: &[u8]) -> Result<Value, ProviderError> {
    let parsed = match serde_json::from_slice::<Value>(body) {
        Ok(value) => Some(value),
        Err(_) if (200..300).contains(&status) => {
            return Err(provider_error(
                502,
                "upstream_error",
                "Monid returned invalid JSON",
            ));
        }
        Err(_) => None,
    };
    if let Some(value) = &parsed {
        if is_run_object(value) {
            return Ok(value.clone());
        }
        if is_error_envelope(value) {
            return Err(monid_error(status, value));
        }
    }
    if !(200..300).contains(&status) {
        return Err(upstream_http_error(status, body));
    }
    Err(provider_error(
        502,
        "upstream_error",
        "Monid run response has no runId/status",
    ))
}

/// Parse a `GET /v1/runs/{runId}` response (run body wins over error-shaped fields).
pub(crate) fn parse_poll_response(status: u16, body: &[u8]) -> Result<Value, ProviderError> {
    if !(200..=299).contains(&status) {
        return Err(upstream_http_error(status, body));
    }
    let value: Value = serde_json::from_slice(body).map_err(|error| {
        provider_error(
            502,
            "upstream_error",
            format!("Monid returned invalid JSON: {error}"),
        )
    })?;
    if is_run_object(&value) {
        return Ok(value);
    }
    if is_error_envelope(&value) {
        return Err(monid_error(502, &value));
    }
    Err(provider_error(
        502,
        "upstream_error",
        "Monid run response has no runId/status",
    ))
}

pub(crate) fn blocked_error(value: &Value) -> ProviderError {
    let reason = value
        .get("reason")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|reason| !reason.is_empty())
        .map(|reason| truncate(reason, 500));
    provider_error(
        402,
        "blocked",
        reason.unwrap_or_else(|| "Monid blocked the run".to_string()),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunState {
    Pending,
    Terminal,
    Blocked,
}

pub(crate) fn run_state(value: &Value) -> Result<RunState, ProviderError> {
    match value.get("status").and_then(Value::as_str) {
        Some("READY" | "RUNNING" | "STOPPING") => Ok(RunState::Pending),
        Some("BLOCKED") => Ok(RunState::Blocked),
        Some("COMPLETED" | "FAILED" | "STOPPED" | "TIMED_OUT") => Ok(RunState::Terminal),
        Some(other) => Err(provider_error(
            502,
            "upstream_error",
            format!("unexpected Monid run status `{other}`"),
        )),
        None => Err(provider_error(
            502,
            "upstream_error",
            "Monid run has no status",
        )),
    }
}

/// A terminal run whose provider response was non-2xx, or whose status is FAILED /
/// TIMED_OUT / STOPPED, becomes a provider error; a completed 2xx run is `None`.
pub(crate) fn run_failure(value: &Value) -> Option<ProviderError> {
    match value.get("status").and_then(Value::as_str) {
        Some("COMPLETED") => {
            let provider_status = value
                .pointer("/providerResponse/httpStatus")
                .and_then(Value::as_u64)
                .map(|status| status as u16);
            match provider_status {
                Some(status) if !(200..=299).contains(&status) => Some(provider_error(
                    status,
                    "upstream_error",
                    format!("Monid job endpoint returned HTTP {status}"),
                )),
                _ => None,
            }
        }
        Some("FAILED") => Some(provider_error(
            502,
            "run_failed",
            format_run_message(value, "Monid run FAILED"),
        )),
        Some("TIMED_OUT") => Some(provider_error(
            504,
            "timeout",
            format_run_message(value, "Monid run TIMED_OUT"),
        )),
        Some("STOPPED") => Some(provider_error(
            502,
            "run_stopped",
            format_run_message(value, "Monid run was STOPPED"),
        )),
        _ => None,
    }
}

fn format_run_message(value: &Value, fallback: &str) -> String {
    let mut message = fallback.to_string();
    for pointer in ["/error/message", "/error", "/reason", "/message"] {
        if let Some(found) = value
            .pointer(pointer)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|found| !found.is_empty())
        {
            message = format!("{fallback}: {}", truncate(found, 400));
            break;
        }
    }
    message
}

fn money_value(object: &Map<String, Value>) -> Option<f64> {
    if let Some(currency) = object.get("currency").and_then(Value::as_str)
        && currency != "USD"
    {
        return None;
    }
    object
        .get("value")
        .and_then(Value::as_f64)
        .filter(|value| value.is_finite() && *value >= 0.0)
}

/// The run's USD cost: `cost.value`, else `billing.reportedCost` (`MICRO_DOLLAR` / 1e6 or
/// `USD`), else 0 when the declared `price.amount.value` is 0.
pub(crate) fn run_cost_usd(value: &Value) -> Option<f64> {
    if let Some(cost) = value.get("cost").and_then(Value::as_object)
        && let Some(usd) = money_value(cost)
    {
        return Some(usd);
    }
    if let Some(reported) = value
        .pointer("/billing/reportedCost")
        .and_then(Value::as_object)
        && let Some(usd) = money_value(reported)
    {
        match reported.get("unit").and_then(Value::as_str) {
            Some("MICRO_DOLLAR") => return Some(usd / 1_000_000.0),
            Some("USD") => return Some(usd),
            _ => {}
        }
    }
    if let Some(price) = value.pointer("/price/amount").and_then(Value::as_object)
        && money_value(price) == Some(0.0)
    {
        return Some(0.0);
    }
    None
}

pub(crate) fn next_delay(delay: u64, cap: u64) -> u64 {
    (delay.saturating_mul(3) / 2).min(cap)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn builds_run_and_poll_requests() {
        let body = run_body(
            "litescrape",
            "/indeed/search",
            json!({"q": "rust", "limit": 3}),
            0.050001234,
        );
        assert_eq!(body["provider"], "litescrape");
        assert_eq!(body["endpoint"], "/indeed/search");
        assert_eq!(body["input"]["queryParams"]["q"], "rust");
        assert_eq!(body["maxCost"], 0.050001);
        assert_eq!(body["tag"], RUN_TAG);

        let request = run_request("https://api.monid.ai/", "monid-key", &body).expect("run req");
        assert_eq!(request.method, "POST");
        assert_eq!(request.url, "https://api.monid.ai/v1/run");
        assert!(
            request
                .headers
                .contains(&("authorization".to_string(), "Bearer monid-key".to_string()))
        );
        assert!(
            request
                .headers
                .contains(&("content-type".to_string(), "application/json".to_string()))
        );
        let sent: Value =
            serde_json::from_slice(request.body.as_deref().expect("body")).expect("json");
        assert_eq!(sent["provider"], "litescrape");

        assert_eq!(
            run_get_url("https://api.monid.ai/", "run/1 a"),
            "https://api.monid.ai/v1/runs/run%2F1%20a"
        );
        let get = run_get_request("https://api.monid.ai", "monid-key", "run-1");
        assert_eq!(get.method, "GET");
        assert_eq!(get.url, "https://api.monid.ai/v1/runs/run-1");
        assert!(get.body.is_none());
        assert!(
            get.headers
                .contains(&("authorization".to_string(), "Bearer monid-key".to_string()))
        );
    }

    #[test]
    fn maps_monid_error_envelopes() {
        let error = monid_error(
            404,
            &json!({"code":404,"message":"Endpoint '/nope' not found for provider 'nope'","errorCode":"NOT_FOUND"}),
        );
        assert_eq!(error.status, 404);
        assert_eq!(error.code, "NOT_FOUND");
        assert!(error.message.contains("not found"));

        let error = monid_error(
            502,
            &json!({"code":400,"message":"estimate above maxCost","errorCode":"MAX_COST_EXCEEDED"}),
        );
        assert_eq!(error.status, 400);
        assert_eq!(error.code, "MAX_COST_EXCEEDED");

        let error = monid_error(503, &json!({"message":"no error code"}));
        assert_eq!(error.status, 503);
        assert_eq!(error.code, "upstream_error");

        let error = upstream_http_error(
            429,
            br#"{"code":429,"message":"slow down","errorCode":"RATE_LIMITED"}"#,
        );
        assert_eq!(error.status, 429);
        assert_eq!(error.code, "RATE_LIMITED");
        let error = upstream_http_error(500, b"  boom ");
        assert_eq!(error.status, 500);
        assert_eq!(error.code, "upstream_error");
        assert_eq!(error.message, "boom");
        let error = upstream_http_error(500, b"");
        assert_eq!(error.message, "Monid returned HTTP 500");
    }

    #[test]
    fn parses_run_bodies_and_error_envelopes() {
        let run =
            json!({"runId":"r1","status":"COMPLETED","cost":{"value":0.00015,"currency":"USD"}});
        let bytes = serde_json::to_vec(&run).expect("json");
        // A synchronous run can arrive with the provider's non-2xx status: the body wins.
        let parsed = parse_run_response(500, &bytes).expect("run body wins");
        assert_eq!(parsed["runId"], "r1");
        let parsed = parse_run_response(202, &bytes).expect("accepted");
        assert_eq!(parsed["status"], "COMPLETED");

        let error = parse_run_response(
            404,
            br#"{"code":404,"message":"nope","errorCode":"NOT_FOUND"}"#,
        )
        .expect_err("error envelope");
        assert_eq!(error.code, "NOT_FOUND");
        assert_eq!(error.status, 404);

        let error = parse_run_response(200, b"not json").expect_err("bad json");
        assert_eq!(error.status, 502);
        let error = parse_run_response(200, br#"{"hello":1}"#).expect_err("no run");
        assert_eq!(error.status, 502);
        let error = parse_run_response(502, b"bad gateway").expect_err("non-2xx text");
        assert_eq!(error.status, 502);
        assert_eq!(error.message, "bad gateway");
    }

    #[test]
    fn parses_poll_responses() {
        let run = json!({"runId":"r1","status":"RUNNING"});
        let parsed =
            parse_poll_response(200, &serde_json::to_vec(&run).expect("json")).expect("run");
        assert_eq!(parsed["status"], "RUNNING");
        let error = parse_poll_response(
            200,
            b"{\"code\":400,\"message\":\"x\",\"errorCode\":\"BAD\"}",
        )
        .expect_err("envelope");
        assert_eq!(error.status, 400);
        assert_eq!(error.code, "BAD");
        let error = parse_poll_response(
            404,
            br#"{"code":404,"message":"run not found","errorCode":"NOT_FOUND"}"#,
        )
        .expect_err("404");
        assert_eq!(error.status, 404);
        let error = parse_poll_response(200, b"nope").expect_err("json");
        assert_eq!(error.code, "upstream_error");
    }

    #[test]
    fn classifies_run_states_and_failures() {
        for status in ["READY", "RUNNING", "STOPPING"] {
            assert_eq!(
                run_state(&json!({"runId":"r","status":status})).expect("state"),
                RunState::Pending
            );
        }
        for status in ["COMPLETED", "FAILED", "STOPPED", "TIMED_OUT"] {
            assert_eq!(
                run_state(&json!({"runId":"r","status":status})).expect("state"),
                RunState::Terminal
            );
        }
        assert_eq!(
            run_state(&json!({"runId":"r","status":"BLOCKED"})).expect("state"),
            RunState::Blocked
        );
        assert_eq!(
            run_state(&json!({"runId":"r"}))
                .expect_err("missing")
                .status,
            502
        );
        assert_eq!(
            run_state(&json!({"runId":"r","status":"WHAT"}))
                .expect_err("unknown")
                .status,
            502
        );

        let blocked = blocked_error(&json!({"status":"BLOCKED","reason":"budget cap hit"}));
        assert_eq!(blocked.status, 402);
        assert_eq!(blocked.code, "blocked");
        assert_eq!(blocked.message, "budget cap hit");
        assert_eq!(
            blocked_error(&json!({"status":"BLOCKED"})).message,
            "Monid blocked the run"
        );

        assert!(
            run_failure(&json!({"status":"COMPLETED","providerResponse":{"httpStatus":200}}))
                .is_none()
        );
        let failed =
            run_failure(&json!({"status":"COMPLETED","providerResponse":{"httpStatus":404}}))
                .expect("provider 404");
        assert_eq!(failed.status, 404);
        assert_eq!(failed.code, "upstream_error");
        let failed = run_failure(&json!({"status":"FAILED","error":{"message":"upstream broke"}}))
            .expect("failed");
        assert_eq!(failed.status, 502);
        assert_eq!(failed.code, "run_failed");
        assert!(failed.message.contains("upstream broke"));
        let timed_out = run_failure(&json!({"status":"TIMED_OUT"})).expect("timeout");
        assert_eq!(timed_out.status, 504);
        assert_eq!(timed_out.code, "timeout");
        let stopped = run_failure(&json!({"status":"STOPPED"})).expect("stopped");
        assert_eq!(stopped.code, "run_stopped");
        assert!(run_failure(&json!({"status":"RUNNING"})).is_none());
    }

    #[test]
    fn parses_run_cost_fields() {
        assert_eq!(
            run_cost_usd(&json!({"status":"COMPLETED","cost":{"value":0.02,"currency":"USD"}})),
            Some(0.02)
        );
        assert_eq!(
            run_cost_usd(&json!({"status":"COMPLETED","cost":{"value":1.0,"currency":"EUR"}})),
            None
        );
        assert_eq!(
            run_cost_usd(
                &json!({"status":"COMPLETED","billing":{"reportedCost":{"currency":"USD","value":150,"unit":"MICRO_DOLLAR"}}})
            ),
            Some(0.00015)
        );
        assert_eq!(
            run_cost_usd(
                &json!({"billing":{"reportedCost":{"currency":"USD","value":0.5,"unit":"USD"}}})
            ),
            Some(0.5)
        );
        assert_eq!(
            run_cost_usd(&json!({"price":{"amount":{"value":0,"currency":"USD"}}})),
            Some(0.0)
        );
        assert_eq!(
            run_cost_usd(&json!({"price":{"amount":{"value":0.02,"currency":"USD"}}})),
            None
        );
        assert_eq!(run_cost_usd(&json!({"status":"RUNNING"})), None);
    }

    #[test]
    fn backoff_grows_and_caps() {
        assert_eq!(next_delay(1_000, 2_000), 1_500);
        assert_eq!(next_delay(1_500, 2_000), 2_000);
        assert_eq!(next_delay(2_000, 2_000), 2_000);
    }
}
