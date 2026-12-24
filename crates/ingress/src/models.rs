//! `GET /v1/models`: canonical names of all standardized-surface models (deduplicated,
//! sorted by id ascending) in the OpenAI shape, or the Anthropic shape iff
//! `anthropic-version` or `x-api-key` is present (data-shapes §5, D76). Opt-in
//! `?include=pricing,aliases` adds per-model effective prices and aliases (D141).

use std::collections::HashMap;
use std::sync::Arc;

use atomic_router_catalog::PublicModel;
use atomic_router_shared::error::{ErrorKind, RouterError};
use atomic_router_shared::price::Price;
use axum::http::HeaderMap;
use axum::response::Response;
use serde_json::{Value, json};

use crate::IngressState;
use crate::errors;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Include {
    pricing: bool,
    aliases: bool,
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) = (
                (bytes[index + 1] as char).to_digit(16),
                (bytes[index + 2] as char).to_digit(16),
            )
        {
            out.push((high * 16 + low) as u8);
            index += 3;
            continue;
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn parse_include(query: Option<&str>) -> Result<Include, RouterError> {
    let mut include = Include::default();
    let Some(query) = query else {
        return Ok(include);
    };
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if percent_decode(key) != "include" {
            continue;
        }
        let decoded = percent_decode(value);
        for token in decoded.split(',').map(str::trim).filter(|t| !t.is_empty()) {
            match token {
                "pricing" => include.pricing = true,
                "aliases" => include.aliases = true,
                other => {
                    return Err(RouterError::new(
                        ErrorKind::InvalidRequest,
                        format!("unknown include value {other:?}; expected pricing or aliases"),
                    )
                    .with_field("include"));
                }
            }
        }
    }
    Ok(include)
}

fn per_million(price: &Price, measure: &str) -> Option<f64> {
    let mut found = false;
    let mut total = 0.0;
    for rule in &price.rules {
        if rule.measure == measure && rule.per > 0.0 {
            total += rule.rate * 1_000_000.0 / rule.per;
            found = true;
        }
    }
    found.then_some(total)
}

fn pricing_json(row: &PublicModel) -> Value {
    json!({
        "currency": row.price.currency,
        "input_per_million": per_million(&row.price, "input_tokens"),
        "output_per_million": per_million(&row.price, "output_tokens"),
        "cached_input_per_million": per_million(&row.price, "cached_input_tokens"),
        "rules": row.price.rules,
        "source": row.price_source.as_str(),
        "surface": row.surface.as_str(),
    })
}

pub(crate) fn handle(
    state: Arc<IngressState>,
    request_id: String,
    headers: &HeaderMap,
    query: Option<&str>,
) -> Response {
    let include = match parse_include(query) {
        Ok(include) => include,
        Err(error) => return errors::error_response(&error, &request_id),
    };
    let names = match state.catalog.canonical_models() {
        Ok(names) => names,
        Err(error) => return errors::error_response(&error, &request_id),
    };
    let pricing: HashMap<String, PublicModel> = if include.pricing {
        match state.catalog.public_models() {
            Ok(rows) => {
                let mut map = HashMap::new();
                for row in rows {
                    map.entry(row.name.clone()).or_insert(row);
                }
                map
            }
            Err(error) => return errors::error_response(&error, &request_id),
        }
    } else {
        HashMap::new()
    };
    let aliases: HashMap<String, Vec<String>> = if include.aliases {
        match state.catalog.aliases() {
            Ok(aliases) => {
                let mut map: HashMap<String, Vec<String>> = HashMap::new();
                for (alias, target) in aliases {
                    map.entry(target).or_default().push(alias);
                }
                for values in map.values_mut() {
                    values.sort();
                }
                map
            }
            Err(error) => return errors::error_response(&error, &request_id),
        }
    } else {
        HashMap::new()
    };
    let anthropic = headers.contains_key("anthropic-version") || headers.contains_key("x-api-key");
    let add_includes = |entry: &mut Value, id: &str| {
        if include.pricing {
            entry["pricing"] = pricing.get(id).map(pricing_json).unwrap_or(Value::Null);
        }
        if include.aliases {
            entry["aliases"] = json!(aliases.get(id).cloned().unwrap_or_default());
        }
    };
    let body = if anthropic {
        let mut data: Vec<Value> = Vec::with_capacity(names.len());
        for id in &names {
            let mut entry = json!({
                "id": id,
                "display_name": id,
                "created_at": "1970-01-01T00:00:00Z",
                "type": "model",
            });
            add_includes(&mut entry, id);
            data.push(entry);
        }
        json!({
            "data": data,
            "has_more": false,
            "first_id": names.first(),
            "last_id": names.last(),
        })
    } else {
        let mut data: Vec<Value> = Vec::with_capacity(names.len());
        for id in &names {
            let mut entry = json!({
                "id": id,
                "object": "model",
                "created": 0,
                "owned_by": "atomic-router",
            });
            add_includes(&mut entry, id);
            data.push(entry);
        }
        json!({
            "object": "list",
            "data": data,
        })
    };
    errors::json_ok(body, &request_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn include_parsing() {
        assert_eq!(parse_include(None).unwrap(), Include::default());
        assert_eq!(
            parse_include(Some("include=pricing")).unwrap(),
            Include {
                pricing: true,
                aliases: false
            }
        );
        assert_eq!(
            parse_include(Some("include=aliases,pricing&x=1")).unwrap(),
            Include {
                pricing: true,
                aliases: true
            }
        );
        assert_eq!(
            parse_include(Some("include=pricing%2Caliases")).unwrap(),
            Include {
                pricing: true,
                aliases: true
            }
        );
        let err = parse_include(Some("include=bogus")).unwrap_err();
        assert_eq!(err.kind, ErrorKind::InvalidRequest);
        assert_eq!(err.details.unwrap()["field"], "include");
    }

    #[test]
    fn per_million_scales_rules() {
        let price = Price {
            currency: "USD".to_string(),
            rules: vec![
                atomic_router_shared::price::PriceRule {
                    measure: "input_tokens".to_string(),
                    rate: 0.5,
                    per: 1_000_000.0,
                },
                atomic_router_shared::price::PriceRule {
                    measure: "output_tokens".to_string(),
                    rate: 2.0,
                    per: 1_000.0,
                },
            ],
        };
        assert_eq!(per_million(&price, "input_tokens"), Some(0.5));
        assert_eq!(per_million(&price, "output_tokens"), Some(2000.0));
        assert_eq!(per_million(&price, "cached_input_tokens"), None);
    }
}
