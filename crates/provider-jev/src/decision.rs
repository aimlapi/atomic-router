//! Decision surface mapping for Jev (D150): `atomic-router.decision.request/v1` ↔
//! `POST {base_url}/v1/systemone`. Questions gain the optional D150 `type`
//! (`choice` default, `noul`, `score`, `box`) and `criteria`; the request gains the
//! optional top-level `assets` map (images), which also turns on the
//! `TypeSafe-Danger-Zone-Images: true` header the OpenAPI requires for images/box.

use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use crate::{
    CallResult, Invocation, ProviderError, apply_extensions, http_post_json, json_bytes,
    json_error, parse_envelope, parse_json_body, provider_error,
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
    let built = build_systemone_body(&request, model)?;
    let response = http_post_json(
        &format!("{base_url}/v1/systemone"),
        api_key,
        &built.body,
        built.danger_zone,
    )?;
    if !(200..300).contains(&response.status) {
        return Err(crate::http_error(response.status, &response.body));
    }
    Ok(CallResult::Complete(parse_systemone_response(
        &response.body,
    )?))
}

/// The upstream `SystemOneRequest` body plus whether the request needs the
/// `TypeSafe-Danger-Zone-Images: true` header (assets or a box question).
pub(super) struct SystemOneCall {
    pub body: Value,
    pub danger_zone: bool,
}

pub(super) fn build_systemone_body(
    request: &Map<String, Value>,
    model: &str,
) -> Result<SystemOneCall, ProviderError> {
    let questions = request
        .get("questions")
        .and_then(Value::as_array)
        .filter(|questions| !questions.is_empty())
        .ok_or_else(|| {
            provider_error(400, "invalid_request", "decision payload has no questions")
        })?;
    let mut mapped = Map::new();
    let mut seen_ids = BTreeSet::new();
    let mut has_box = false;
    for (index, question) in questions.iter().enumerate() {
        let question = question.as_object().ok_or_else(|| {
            provider_error(
                400,
                "invalid_request",
                format!("decision question {index} must be an object"),
            )
        })?;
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
        if !seen_ids.insert(id.to_string()) {
            return Err(provider_error(
                400,
                "invalid_request",
                format!("decision question id `{id}` is duplicated"),
            ));
        }
        let kind = match question.get("type") {
            None | Some(Value::Null) => "choice",
            Some(Value::String(kind)) => kind.as_str(),
            Some(_) => {
                return Err(provider_error(
                    400,
                    "invalid_request",
                    format!("decision question `{id}` type must be a string"),
                ));
            }
        };
        let instructions = question.get("prompt").cloned().ok_or_else(|| {
            provider_error(
                400,
                "invalid_request",
                format!("decision question `{id}` has no prompt"),
            )
        })?;
        let mapped_question = match kind {
            "choice" => map_choice(id, instructions, question)?,
            "noul" => map_noul(id, instructions, question)?,
            "score" => map_score(id, instructions, question)?,
            "box" => {
                has_box = true;
                json!({"type": "box", "instructions": instructions})
            }
            other => {
                return Err(provider_error(
                    400,
                    "invalid_request",
                    format!(
                        "decision question kind `{other}` is not supported (choice, noul, score, box)"
                    ),
                ));
            }
        };
        mapped.insert(id.to_string(), mapped_question);
    }

    let mut body = Map::new();
    body.insert("model".to_string(), Value::String(model.to_string()));
    if let Some(state) = request.get("state").filter(|state| !state.is_null()) {
        if !matches!(state, Value::String(_) | Value::Object(_) | Value::Array(_)) {
            return Err(provider_error(
                400,
                "invalid_request",
                "decision state must be a string, object or array",
            ));
        }
        body.insert("state".to_string(), state.clone());
    }
    body.insert("questions".to_string(), Value::Object(mapped));

    let mut danger_zone = has_box;
    if let Some(assets) = request.get("assets").filter(|assets| !assets.is_null()) {
        let assets = assets.as_object().ok_or_else(|| {
            provider_error(400, "invalid_request", "decision assets must be an object")
        })?;
        if !assets.is_empty() {
            let mut mapped_assets = Map::new();
            for (placeholder, asset) in assets {
                if placeholder.is_empty() {
                    return Err(provider_error(
                        400,
                        "invalid_request",
                        "decision asset placeholder must be non-empty",
                    ));
                }
                let asset = asset.as_object().ok_or_else(|| {
                    provider_error(
                        400,
                        "invalid_request",
                        format!("decision asset `{placeholder}` must be an object"),
                    )
                })?;
                let mime = asset.get("mime").and_then(Value::as_str).ok_or_else(|| {
                    provider_error(
                        400,
                        "invalid_request",
                        format!("decision asset `{placeholder}` has no mime"),
                    )
                })?;
                let format = match mime {
                    "image/png" => "png",
                    "image/jpeg" => "jpg",
                    other => {
                        return Err(provider_error(
                            400,
                            "invalid_request",
                            format!(
                                "decision asset `{placeholder}` mime `{other}` must be image/png or image/jpeg"
                            ),
                        ));
                    }
                };
                let data_base64 = asset
                    .get("data_base64")
                    .and_then(Value::as_str)
                    .filter(|data| !data.is_empty())
                    .ok_or_else(|| {
                        provider_error(
                            400,
                            "invalid_request",
                            format!("decision asset `{placeholder}` has no data_base64"),
                        )
                    })?;
                mapped_assets.insert(
                    placeholder.clone(),
                    json!({"type": "image", "format": format, "data_base64": data_base64}),
                );
            }
            body.insert("assets".to_string(), Value::Object(mapped_assets));
            danger_zone = true;
        }
    }
    apply_extensions(&mut body, request);
    Ok(SystemOneCall {
        body: Value::Object(body),
        danger_zone,
    })
}

fn map_choice(
    id: &str,
    instructions: Value,
    question: &Map<String, Value>,
) -> Result<Value, ProviderError> {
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
    Ok(json!({
        "type": "choice",
        "instructions": instructions,
        "criteria": Value::Object(criteria),
    }))
}

fn map_noul(
    id: &str,
    instructions: Value,
    question: &Map<String, Value>,
) -> Result<Value, ProviderError> {
    let criteria = match question.get("criteria") {
        None | Some(Value::Null) => None,
        Some(Value::Object(object)) => {
            let mut mapped = Map::new();
            for (key, value) in object {
                if key != "true" && key != "false" {
                    return Err(provider_error(
                        400,
                        "invalid_request",
                        format!(
                            "decision question `{id}` noul criteria key `{key}` must be true or false"
                        ),
                    ));
                }
                mapped.insert(key.clone(), value.clone());
            }
            Some(Value::Object(mapped))
        }
        Some(_) => {
            return Err(provider_error(
                400,
                "invalid_request",
                format!("decision question `{id}` noul criteria must be an object"),
            ));
        }
    };
    let mut mapped = Map::new();
    mapped.insert("type".to_string(), Value::String("noul".to_string()));
    mapped.insert("instructions".to_string(), instructions);
    if let Some(criteria) = criteria {
        mapped.insert("criteria".to_string(), criteria);
    }
    Ok(Value::Object(mapped))
}

fn map_score(
    id: &str,
    instructions: Value,
    question: &Map<String, Value>,
) -> Result<Value, ProviderError> {
    let criteria = question
        .get("criteria")
        .and_then(Value::as_array)
        .filter(|criteria| (1..=10).contains(&criteria.len()))
        .ok_or_else(|| {
            provider_error(
                400,
                "invalid_request",
                format!("decision question `{id}` score needs criteria with 1 to 10 items"),
            )
        })?;
    for item in criteria {
        if !matches!(item, Value::String(_) | Value::Object(_) | Value::Array(_)) {
            return Err(provider_error(
                400,
                "invalid_request",
                format!(
                    "decision question `{id}` score criteria items must be strings or JSON values"
                ),
            ));
        }
    }
    Ok(json!({
        "type": "score",
        "instructions": instructions,
        "criteria": criteria,
    }))
}

pub(super) fn parse_systemone_response(body: &[u8]) -> Result<Vec<u8>, ProviderError> {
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
        let answer = answer.as_object().ok_or_else(|| {
            provider_error(
                502,
                "upstream_error",
                format!("decision answer `{question_id}` must be an object"),
            )
        })?;
        let answer_type = answer.get("type").and_then(Value::as_str).ok_or_else(|| {
            provider_error(
                502,
                "upstream_error",
                format!("decision answer `{question_id}` has no type"),
            )
        })?;
        match answer_type {
            "choice" => out_answers.push(json!({
                "question_id": question_id,
                "type": "choice",
                "choice": answer.get("choice").cloned().unwrap_or(Value::Null),
                "confidence": answer.get("confidence").cloned().unwrap_or(json!(0.0)),
                "probabilities": answer.get("probabilities").cloned().unwrap_or_else(|| json!({})),
            })),
            "noul" => out_answers.push(json!({
                "question_id": question_id,
                "type": "noul",
                "noul": answer.get("noul").cloned().unwrap_or(Value::Null),
            })),
            "score" => out_answers.push(json!({
                "question_id": question_id,
                "type": "score",
                "score": answer.get("score").cloned().unwrap_or(Value::Null),
                "confidence": answer.get("confidence").cloned().unwrap_or(json!(0.0)),
                "legend": answer.get("legend").cloned().unwrap_or_else(|| json!({})),
                "probabilities": answer.get("probabilities").cloned().unwrap_or_else(|| json!({})),
            })),
            "box" => out_answers.push(json!({
                "question_id": question_id,
                "type": "box",
                "box": answer.get("box").cloned().unwrap_or(Value::Null),
                "confidence": answer.get("confidence").cloned().unwrap_or(Value::Null),
            })),
            other => {
                return Err(provider_error(
                    502,
                    "upstream_error",
                    format!("decision answer `{question_id}` has unsupported type `{other}`"),
                ));
            }
        }
    }
    let usage = value.get("usage").and_then(Value::as_object);
    let input_tokens = usage
        .and_then(|usage| usage.get("input_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let output_tokens = usage
        .and_then(|usage| usage.get("output_tokens"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let out = json!({
        "schema": DECISION_RESPONSE_SCHEMA,
        "answers": out_answers,
        "usage": {
            "input_tokens": input_tokens,
            "output_tokens": output_tokens,
            "cached_input_tokens": 0,
            "measures": {"requests": 1},
        },
    });
    json_bytes(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn object(value: Value) -> Map<String, Value> {
        value.as_object().cloned().expect("object")
    }

    #[test]
    fn default_choice_mapping_matches_aimlapi() {
        // Same fixture and expected mapping as `provider-aimlapi`'s decision tests: the
        // existing default (choice) shape is unchanged by D150.
        let request = object(json!({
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
        }));
        let built = build_systemone_body(&request, "jev-1.16.0").expect("builds");
        assert!(!built.danger_zone);
        let body = built.body;
        assert_eq!(body["model"], "jev-1.16.0");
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
        assert_eq!(body["model"], "jev-1.16.0");
    }

    #[test]
    fn maps_noul_score_and_box_questions() {
        let request = object(json!({
            "schema": DECISION_REQUEST_SCHEMA,
            "state": "I was charged twice. Please help.",
            "questions": [
                {
                    "id": "spam",
                    "type": "noul",
                    "prompt": "Is this spam?",
                    "criteria": {"true": "Unsolicited advertising", "false": {"task": "legit"}}
                },
                {
                    "id": "plain",
                    "type": "noul",
                    "prompt": {"task": "Is it urgent?"}
                },
                {
                    "id": "urgency",
                    "type": "score",
                    "prompt": "How urgent?",
                    "criteria": ["Can wait", "This week", "Today"]
                },
                {
                    "id": "logo",
                    "type": "box",
                    "prompt": "Locate the logo"
                }
            ]
        }));
        let built = build_systemone_body(&request, "jev-1.14.0").expect("builds");
        assert!(built.danger_zone, "box needs the Danger-Zone header");
        let body = built.body;
        assert_eq!(
            body["questions"]["spam"],
            json!({
                "type": "noul",
                "instructions": "Is this spam?",
                "criteria": {"true": "Unsolicited advertising", "false": {"task": "legit"}}
            })
        );
        assert_eq!(
            body["questions"]["plain"],
            json!({"type": "noul", "instructions": {"task": "Is it urgent?"}})
        );
        assert_eq!(
            body["questions"]["urgency"],
            json!({
                "type": "score",
                "instructions": "How urgent?",
                "criteria": ["Can wait", "This week", "Today"]
            })
        );
        assert_eq!(
            body["questions"]["logo"],
            json!({"type": "box", "instructions": "Locate the logo"})
        );
    }

    #[test]
    fn maps_assets_and_requires_the_danger_zone_header() {
        let request = object(json!({
            "schema": DECISION_REQUEST_SCHEMA,
            "state": "Image <img1> and <img2>",
            "questions": [{"id": "q1", "prompt": "Which color?", "options": [{"value": "red"}]}],
            "assets": {
                "<img1>": {"mime": "image/png", "data_base64": "iVBORw0KGgo="},
                "<img2>": {"mime": "image/jpeg", "data_base64": "/9j/4AAQ"}
            }
        }));
        let built = build_systemone_body(&request, "jev-latest").expect("builds");
        assert!(built.danger_zone);
        assert_eq!(
            built.body["assets"],
            json!({
                "<img1>": {"type": "image", "format": "png", "data_base64": "iVBORw0KGgo="},
                "<img2>": {"type": "image", "format": "jpg", "data_base64": "/9j/4AAQ"}
            })
        );
        assert!(built.body.get("extensions").is_none());

        let headers = crate::request_headers("key", Some("application/json"), built.danger_zone);
        assert!(
            headers
                .iter()
                .any(|(name, value)| { name == "TypeSafe-Danger-Zone-Images" && value == "true" })
        );

        let no_assets = object(json!({
            "schema": DECISION_REQUEST_SCHEMA,
            "state": "text",
            "questions": [{"id": "q1", "prompt": "p", "options": [{"value": "a"}]}]
        }));
        let built = build_systemone_body(&no_assets, "jev-latest").expect("builds");
        assert!(!built.danger_zone);
        let headers = crate::request_headers("key", Some("application/json"), false);
        assert!(
            !headers
                .iter()
                .any(|(name, _)| name == "TypeSafe-Danger-Zone-Images")
        );
    }

    #[test]
    fn rejects_unknown_types_and_malformed_questions() {
        let cases = [
            json!({"schema": DECISION_REQUEST_SCHEMA, "state": "x", "questions": []}),
            json!({"schema": DECISION_REQUEST_SCHEMA, "state": "x", "questions": [{"id": "q", "type": "unknown", "prompt": "p"}]}),
            json!({"schema": DECISION_REQUEST_SCHEMA, "state": "x", "questions": [{"id": "q", "prompt": "p"}]}),
            json!({"schema": DECISION_REQUEST_SCHEMA, "state": "x", "questions": [{"id": "q", "type": "score", "prompt": "p"}]}),
            json!({"schema": DECISION_REQUEST_SCHEMA, "state": "x", "questions": [{"id": "q", "type": "score", "prompt": "p", "criteria": []}]}),
            json!({"schema": DECISION_REQUEST_SCHEMA, "state": "x", "questions": [{"id": "q", "type": "score", "prompt": "p", "criteria": [1, 2]}]}),
            json!({"schema": DECISION_REQUEST_SCHEMA, "state": "x", "questions": [{"id": "q", "type": "noul", "prompt": "p", "criteria": {"maybe": "?"}}]}),
            json!({"schema": DECISION_REQUEST_SCHEMA, "state": "x", "questions": [{"id": "q", "type": "noul", "prompt": "p", "criteria": ["a"]}]}),
            json!({"schema": DECISION_REQUEST_SCHEMA, "state": "x", "questions": [{"id": "q", "type": "box", "prompt": "p"}], "assets": {"a": {"mime": "image/gif", "data_base64": "AA=="}}}),
            json!({"schema": DECISION_REQUEST_SCHEMA, "state": "x", "questions": [{"id": "q", "type": "box", "prompt": "p"}], "assets": {"a": {"mime": "image/png"}}}),
            json!({"schema": DECISION_REQUEST_SCHEMA, "state": 5, "questions": [{"id": "q", "type": "box", "prompt": "p"}]}),
            json!({"schema": DECISION_REQUEST_SCHEMA, "state": "x", "questions": [{"id": "q", "type": "box"}, {"id": "q", "type": "box", "prompt": "p"}]}),
        ];
        for case in cases {
            let error = build_systemone_body(&object(case.clone()), "jev-latest")
                .err()
                .unwrap_or_else(|| panic!("expected invalid_request for {case}"));
            assert_eq!(error.status, 400, "{case}");
            assert_eq!(error.code, "invalid_request", "{case}");
        }
    }

    #[test]
    fn maps_all_answer_types_and_usage() {
        let body = json!({
            "model": "jev-latest",
            "answers": {
                "logo": {
                    "type": "box",
                    "box": {"top": 0.2, "bottom": 0.66, "left": 0.19, "right": 0.68},
                    "confidence": 0.9
                },
                "spam": {"type": "noul", "noul": 0.98},
                "tone": {
                    "type": "choice",
                    "choice": "billing",
                    "confidence": 0.93,
                    "probabilities": {"billing": 0.93, "technical": 0.07}
                },
                "urgency": {
                    "type": "score",
                    "score": 1.7,
                    "confidence": 0.9,
                    "legend": {"0": "Can wait"},
                    "probabilities": {"0": 0.1}
                }
            },
            "usage": {"input_tokens": 123, "output_tokens": 7}
        });
        let out: Value = serde_json::from_slice(
            &parse_systemone_response(body.to_string().as_bytes()).expect("parses"),
        )
        .expect("JSON");
        assert_eq!(out["schema"], DECISION_RESPONSE_SCHEMA);
        let answers = out["answers"].as_array().expect("answers");
        let answer = |id: &str| {
            answers
                .iter()
                .find(|answer| answer["question_id"] == id)
                .unwrap_or_else(|| panic!("missing answer {id}"))
                .clone()
        };
        // serde_json maps are key-sorted: logo, spam, tone, urgency.
        assert_eq!(
            answer("logo"),
            json!({
                "question_id": "logo",
                "type": "box",
                "box": {"top": 0.2, "bottom": 0.66, "left": 0.19, "right": 0.68},
                "confidence": 0.9
            })
        );
        assert_eq!(
            answer("spam"),
            json!({"question_id": "spam", "type": "noul", "noul": 0.98})
        );
        assert_eq!(
            answer("tone"),
            json!({
                "question_id": "tone",
                "type": "choice",
                "choice": "billing",
                "confidence": 0.93,
                "probabilities": {"billing": 0.93, "technical": 0.07}
            })
        );
        assert_eq!(
            answer("urgency"),
            json!({
                "question_id": "urgency",
                "type": "score",
                "score": 1.7,
                "confidence": 0.9,
                "legend": {"0": "Can wait"},
                "probabilities": {"0": 0.1}
            })
        );
        assert_eq!(
            out["usage"],
            json!({
                "input_tokens": 123,
                "output_tokens": 7,
                "cached_input_tokens": 0,
                "measures": {"requests": 1}
            })
        );
    }

    #[test]
    fn rejects_malformed_answers() {
        let error = parse_systemone_response(br#"{"model":"jev-latest"}"#).expect_err("no answers");
        assert_eq!((error.status, error.code.as_str()), (502, "upstream_error"));
        let error = parse_systemone_response(br#"{"answers":{"q":{"type":"weird"}}}"#)
            .expect_err("unknown type");
        assert_eq!((error.status, error.code.as_str()), (502, "upstream_error"));
        let error =
            parse_systemone_response(br#"{"answers":{"q":{"noul":0.4}}}"#).expect_err("no type");
        assert_eq!((error.status, error.code.as_str()), (502, "upstream_error"));
        let error = parse_systemone_response(b"not json").expect_err("json");
        assert_eq!((error.status, error.code.as_str()), (502, "upstream_error"));
    }
}
