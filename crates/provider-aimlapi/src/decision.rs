//! Decision surface (D121): `atomic-router.decision.request/v1` ↔ aimlapi
//! `POST /v1/decisions`. The normalized questions array becomes aimlapi's map keyed by
//! question id with `type: "choice"`, `instructions` and a `criteria` map
//! (`option.value` → `option.description ?? null`); only choice questions are mapped.

use serde_json::{Map, Value, json};

use crate::{
    CallResult, Invocation, ProviderError, apply_extensions, http_post_json, json_bytes,
    json_error, normalize_usage, parse_envelope, parse_json_body, provider_error,
    upstream_http_error,
};

pub(super) const DECISION_REQUEST_SCHEMA: &str = "atomic-router.decision.request/v1";
pub(super) const DECISION_RESPONSE_SCHEMA: &str = "atomic-router.decision.response/v1";

pub(super) fn decision(
    call: &Invocation,
    api_key: &str,
    base_url: &str,
) -> Result<CallResult, ProviderError> {
    let request = parse_envelope(&call.payload, DECISION_REQUEST_SCHEMA, "decision")?;
    let model = call
        .model
        .as_deref()
        .filter(|model| !model.is_empty())
        .or_else(|| {
            request
                .get("model")
                .and_then(Value::as_str)
                .filter(|model| !model.is_empty())
        })
        .ok_or_else(|| {
            provider_error(400, "invalid_request", "decision invocation has no model")
        })?;
    let body = build_decision_request(&request, model)?;
    let response = http_post_json(&format!("{base_url}/decisions"), api_key, false, &body)?;
    if !(200..300).contains(&response.status) {
        return Err(upstream_http_error(response.status, &response.body));
    }
    Ok(CallResult::Complete(parse_decision_response(
        &response.body,
    )?))
}

fn build_decision_request(
    request: &Map<String, Value>,
    model: &str,
) -> Result<Value, ProviderError> {
    let questions = request
        .get("questions")
        .and_then(Value::as_array)
        .filter(|questions| !questions.is_empty())
        .ok_or_else(|| {
            provider_error(400, "invalid_request", "decision payload has no questions")
        })?;
    let mut mapped = Map::new();
    for (index, question) in questions.iter().enumerate() {
        let question = question.as_object().ok_or_else(|| {
            provider_error(
                400,
                "invalid_request",
                format!("decision question {index} must be an object"),
            )
        })?;
        if let Some(kind) = question.get("type").and_then(Value::as_str)
            && kind != "choice"
        {
            return Err(provider_error(
                400,
                "invalid_request",
                format!("decision question kind `{kind}` is not supported (choice only)"),
            ));
        }
        let id = question
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| {
                provider_error(
                    400,
                    "invalid_request",
                    format!("decision question {index} has no id"),
                )
            })?;
        let instructions = question.get("prompt").cloned().ok_or_else(|| {
            provider_error(
                400,
                "invalid_request",
                format!("decision question `{id}` has no prompt"),
            )
        })?;
        let options = question
            .get("options")
            .and_then(Value::as_array)
            .filter(|options| !options.is_empty())
            .ok_or_else(|| {
                provider_error(
                    400,
                    "invalid_request",
                    format!("decision question `{id}` has no options"),
                )
            })?;
        let mut criteria = Map::new();
        for option in options {
            let value = option
                .get("value")
                .and_then(Value::as_str)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| {
                    provider_error(
                        400,
                        "invalid_request",
                        format!("decision question `{id}` option has no value"),
                    )
                })?;
            let description = match option.get("description") {
                Some(Value::String(text)) => Value::String(text.clone()),
                Some(Value::Null) | None => Value::Null,
                Some(other) => other.clone(),
            };
            criteria.insert(value.to_string(), description);
        }
        mapped.insert(
            id.to_string(),
            json!({
                "type": "choice",
                "instructions": instructions,
                "criteria": Value::Object(criteria),
            }),
        );
    }
    let mut body = Map::new();
    body.insert("model".to_string(), Value::String(model.to_string()));
    if let Some(state) = request.get("state").filter(|state| !state.is_null()) {
        body.insert("state".to_string(), state.clone());
    }
    body.insert("questions".to_string(), Value::Object(mapped));
    apply_extensions(&mut body, request);
    Ok(Value::Object(body))
}

fn parse_decision_response(body: &[u8]) -> Result<Vec<u8>, ProviderError> {
    let value = parse_json_body(body)?;
    if let Some(error) = json_error(&value) {
        return Err(error);
    }
    let answers = value
        .get("answers")
        .and_then(Value::as_object)
        .ok_or_else(|| provider_error(502, "upstream_error", "decision response has no answers"))?;
    let mut out_answers = Vec::with_capacity(answers.len());
    for (question_id, answer) in answers {
        let answer_type = answer
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("choice");
        if answer_type != "choice" {
            return Err(provider_error(
                502,
                "upstream_error",
                format!("decision answer `{question_id}` has unsupported type `{answer_type}`"),
            ));
        }
        out_answers.push(json!({
            "question_id": question_id,
            "type": "choice",
            "choice": answer.get("choice").cloned().unwrap_or(Value::Null),
            "confidence": answer.get("confidence").cloned().unwrap_or(json!(0.0)),
            "probabilities": answer.get("probabilities").cloned().unwrap_or_else(|| json!({})),
        }));
    }
    let mut usage = normalize_usage(value.get("usage").unwrap_or(&Value::Null));
    if let Some(measures) = usage.get_mut("measures").and_then(Value::as_object_mut) {
        measures.insert("requests".to_string(), json!(1));
    }
    let out = json!({
        "schema": DECISION_RESPONSE_SCHEMA,
        "answers": out_answers,
        "usage": usage,
    });
    json_bytes(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_request_state_questions_criteria_and_extensions() {
        let request = json!({
            "schema": DECISION_REQUEST_SCHEMA,
            "state": {"ticket": "payments failing 3 days"},
            "questions": [
                {
                    "id": "q1",
                    "prompt": "Which team should handle this?",
                    "options": [
                        {"value": "billing", "description": "Payments, invoices"},
                        {"value": "technical"}
                    ]
                },
                {
                    "id": "q2",
                    "type": "choice",
                    "prompt": "Urgent?",
                    "options": [{"value": "yes", "description": "Now"}, {"value": "no", "description": "Later"}]
                }
            ],
            "extensions": {"images": ["https://example.com/a.png"], "model": "should-not-win"}
        })
        .as_object()
        .expect("object")
        .clone();
        let body = build_decision_request(&request, "liquid/d1.2").expect("builds");
        assert_eq!(body["model"], "liquid/d1.2");
        assert_eq!(body["state"]["ticket"], "payments failing 3 days");
        assert_eq!(body["questions"]["q1"]["type"], "choice");
        assert_eq!(
            body["questions"]["q1"]["instructions"],
            "Which team should handle this?"
        );
        assert_eq!(
            body["questions"]["q1"]["criteria"]["billing"],
            "Payments, invoices"
        );
        assert_eq!(
            body["questions"]["q1"]["criteria"]["technical"],
            Value::Null
        );
        assert_eq!(body["questions"]["q2"]["type"], "choice");
        assert_eq!(body["questions"]["q2"]["criteria"]["yes"], "Now");
        assert!(body.get("extensions").is_none());
        assert_eq!(body["images"][0], "https://example.com/a.png");
        assert_eq!(body["model"], "liquid/d1.2");
    }

    #[test]
    fn omits_null_state_and_rejects_unsupported_questions() {
        let request = json!({
            "schema": DECISION_REQUEST_SCHEMA,
            "state": null,
            "questions": [{"id": "q1", "prompt": "p", "options": [{"value": "a"}]}]
        })
        .as_object()
        .cloned()
        .expect("object");
        let body = build_decision_request(&request, "liquid/d1.2").expect("builds");
        assert!(body.get("state").is_none());

        let noul = json!({
            "schema": DECISION_REQUEST_SCHEMA,
            "state": "x",
            "questions": [{"id": "q1", "type": "noul", "prompt": "yes?", "options": [{"value": "a"}]}]
        })
        .as_object()
        .cloned()
        .expect("object");
        let error = build_decision_request(&noul, "liquid/d1.2").expect_err("rejected");
        assert_eq!(error.status, 400);
        assert_eq!(error.code, "invalid_request");

        let no_options = json!({
            "schema": DECISION_REQUEST_SCHEMA,
            "state": "x",
            "questions": [{"id": "q1", "prompt": "p"}]
        })
        .as_object()
        .cloned()
        .expect("object");
        assert_eq!(
            build_decision_request(&no_options, "liquid/d1.2")
                .expect_err("rejected")
                .code,
            "invalid_request"
        );

        let empty = json!({"schema": DECISION_REQUEST_SCHEMA})
            .as_object()
            .cloned()
            .expect("object");
        assert_eq!(
            build_decision_request(&empty, "liquid/d1.2")
                .expect_err("rejected")
                .code,
            "invalid_request"
        );
    }

    #[test]
    fn maps_answers_and_usage_requests_measure() {
        let body = json!({
            "model": "liquid/d1.2",
            "answers": {
                "q1": {
                    "type": "choice",
                    "choice": "billing",
                    "confidence": 0.93,
                    "probabilities": {"billing": 0.93, "technical": 0.07}
                }
            },
            "usage": {"input_tokens": 32, "output_tokens": 0}
        });
        let out: Value = serde_json::from_slice(
            &parse_decision_response(body.to_string().as_bytes()).expect("parses"),
        )
        .expect("JSON");
        assert_eq!(out["schema"], DECISION_RESPONSE_SCHEMA);
        assert_eq!(out["answers"][0]["question_id"], "q1");
        assert_eq!(out["answers"][0]["type"], "choice");
        assert_eq!(out["answers"][0]["choice"], "billing");
        assert_eq!(out["answers"][0]["confidence"], 0.93);
        assert_eq!(out["answers"][0]["probabilities"]["billing"], 0.93);
        assert_eq!(out["usage"]["input_tokens"], 32);
        assert_eq!(out["usage"]["output_tokens"], 0);
        assert_eq!(out["usage"]["cached_input_tokens"], 0);
        assert_eq!(out["usage"]["measures"]["requests"], 1);
    }

    #[test]
    fn maps_errors_and_malformed_answers() {
        let error = parse_decision_response(
            br#"{"error":{"message":"model not allowed","code":"model_not_allowed"}}"#,
        )
        .expect_err("error");
        assert_eq!(error.status, 502);
        assert_eq!(error.code, "model_not_allowed");
        assert_eq!(error.message, "model not allowed");

        let missing = parse_decision_response(br#"{"model":"liquid/d1.2"}"#).expect_err("error");
        assert_eq!(missing.status, 502);

        let noul = parse_decision_response(br#"{"answers":{"q1":{"type":"noul","noul":0.4}}}"#)
            .expect_err("error");
        assert_eq!(noul.status, 502);
        assert!(noul.message.contains("noul"));

        let invalid = parse_decision_response(b"not json").expect_err("error");
        assert_eq!(invalid.status, 502);
    }
}
