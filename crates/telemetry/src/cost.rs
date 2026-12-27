//! Cost computation from the normalized usage block and an effective price row
//! (data-shapes §3, D62, D85, D105).

use std::collections::BTreeMap;

use atomic_router_shared::price::Price;
use serde_json::{Map, Value};

/// The router's normalized usage block: uncached input, output and cached input tokens
/// plus named counters for media/tools/realtime (`seconds`, `images`, `calls`, …).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cached_tokens_in: u64,
    pub measures: BTreeMap<String, f64>,
}

impl Usage {
    /// Parses a normalized usage JSON object (flat token fields + `measures`).
    pub fn from_json(value: &Value) -> Self {
        fn u64_field(value: &Value, name: &str) -> u64 {
            value.get(name).and_then(Value::as_u64).unwrap_or(0)
        }
        let mut measures = BTreeMap::new();
        if let Some(object) = value.get("measures").and_then(Value::as_object) {
            for (name, quantity) in object {
                if let Some(quantity) = quantity.as_f64() {
                    measures.insert(name.clone(), quantity);
                }
            }
        }
        Self {
            input_tokens: u64_field(value, "input_tokens"),
            output_tokens: u64_field(value, "output_tokens"),
            cached_tokens_in: u64_field(value, "cached_input_tokens"),
            measures,
        }
    }

    /// The `request_attempts.usage` JSON: always `{"measures": {…}}` (D105).
    pub fn measures_json(&self) -> Value {
        let mut measures = Map::new();
        for (name, quantity) in &self.measures {
            measures.insert(name.clone(), Value::from(*quantity));
        }
        Value::Object(Map::from_iter([(
            "measures".to_string(),
            Value::Object(measures),
        )]))
    }
}

/// Detail token measures that are subsets of the uncached `input_tokens` counter.
const INPUT_SUBSETS: [&str; 2] = ["audio_input_tokens", "image_tokens"];
/// Detail token measures that are subsets of the `output_tokens` counter.
const OUTPUT_SUBSETS: [&str; 3] = [
    "reasoning_tokens",
    "audio_output_tokens",
    "image_output_tokens",
];

/// Cost of one attempt: Σ over the usage measures of `quantity × rate / per` for the
/// effective price rules; a measure with no rule costs 0 (D62).
///
/// `usd` is authoritative (D294): when the effective price has a `usd` rule **and** the
/// usage reports a `usd` measure (even `0.0`), only the `usd` rules are charged
/// (`usage.measures.usd × rate / per`) and every other rule is skipped. Otherwise the
/// sum over all matching rules applies.
pub fn compute_cost(price: &Price, usage: &Usage) -> f64 {
    let has_usd_rule = price.rules.iter().any(|rule| rule.measure == "usd");
    if has_usd_rule && let Some(usd) = usage.measures.get("usd") {
        return price
            .rules
            .iter()
            .filter(|rule| rule.measure == "usd" && rule.per > 0.0)
            .map(|rule| usd * rule.rate / rule.per)
            .sum();
    }
    // Token-detail measures are subsets of the base counters (`reasoning_tokens`,
    // `audio_output_tokens`, `image_output_tokens` are inside `output_tokens`;
    // `audio_input_tokens`, `image_tokens` are inside the uncached `input_tokens`; D336).
    // Price-aware: only carve a subset out of its base when the effective price has a
    // rule for that subset, so text-only prices keep billing the whole base count.
    let has_rule = |measure: &str| price.rules.iter().any(|rule| rule.measure == measure);
    let subtract_subsets = |base: f64, subsets: &[&str]| -> f64 {
        let mut quantity = base;
        for subset in subsets {
            if has_rule(subset) {
                quantity -= usage.measures.get(*subset).copied().unwrap_or(0.0);
            }
        }
        quantity.max(0.0)
    };
    let mut quantities: Vec<(&str, f64)> = vec![
        (
            "input_tokens",
            subtract_subsets(usage.input_tokens as f64, &INPUT_SUBSETS),
        ),
        (
            "output_tokens",
            subtract_subsets(usage.output_tokens as f64, &OUTPUT_SUBSETS),
        ),
        ("cached_input_tokens", usage.cached_tokens_in as f64),
    ];
    for (name, quantity) in &usage.measures {
        quantities.push((name.as_str(), *quantity));
    }
    let mut total = 0.0;
    for rule in &price.rules {
        if rule.per <= 0.0 {
            continue;
        }
        for (measure, quantity) in &quantities {
            if rule.measure == *measure {
                total += quantity * rule.rate / rule.per;
            }
        }
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use atomic_router_shared::price::PriceRule;
    use serde_json::json;

    fn price(rules: &[(&str, f64, f64)]) -> Price {
        Price {
            currency: "USD".to_string(),
            rules: rules
                .iter()
                .map(|(measure, rate, per)| PriceRule {
                    measure: (*measure).to_string(),
                    rate: *rate,
                    per: *per,
                })
                .collect(),
        }
    }

    #[test]
    fn chat_cost_sums_input_and_output() {
        let p = price(&[
            ("input_tokens", 1.0, 1000.0),
            ("output_tokens", 2.0, 1000.0),
        ]);
        let usage = Usage {
            input_tokens: 1000,
            output_tokens: 500,
            cached_tokens_in: 0,
            measures: BTreeMap::new(),
        };
        assert!((compute_cost(&p, &usage) - 2.0).abs() < 1e-12);
    }

    #[test]
    fn cached_tokens_use_the_cached_input_tokens_measure() {
        let p = price(&[("cached_input_tokens", 0.5, 1000.0)]);
        let usage = Usage {
            input_tokens: 0,
            output_tokens: 0,
            cached_tokens_in: 2000,
            measures: BTreeMap::new(),
        };
        assert!((compute_cost(&p, &usage) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn custom_measures_and_unmatched_measures() {
        let p = price(&[("seconds", 0.01, 1.0), ("images", 0.5, 1.0)]);
        let mut measures = BTreeMap::new();
        measures.insert("seconds".to_string(), 3.0);
        measures.insert("unknown".to_string(), 99.0);
        let usage = Usage {
            measures,
            ..Usage::default()
        };
        assert!((compute_cost(&p, &usage) - 0.03).abs() < 1e-12);
        assert_eq!(compute_cost(&price(&[]), &usage), 0.0);
    }

    fn usage_with_measures(measures: &[(&str, f64)]) -> Usage {
        Usage {
            input_tokens: 1000,
            output_tokens: 500,
            cached_tokens_in: 0,
            measures: measures
                .iter()
                .map(|(name, quantity)| ((*name).to_string(), *quantity))
                .collect(),
        }
    }

    #[test]
    fn usd_is_authoritative_and_skips_other_rules() {
        let p = price(&[
            ("input_tokens", 1.0, 1000.0),
            ("output_tokens", 2.0, 1000.0),
            ("usd", 1.0, 1.0),
        ]);
        // `calls` + `usd` does not double count: only the actual USD is billed (D294).
        let usage = usage_with_measures(&[("usd", 0.0)]);
        assert_eq!(compute_cost(&p, &usage), 0.0);
        let usage = usage_with_measures(&[("usd", 0.42), ("calls", 1.0)]);
        assert!((compute_cost(&p, &usage) - 0.42).abs() < 1e-12);
        let scaled = price(&[("usd", 2.0, 4.0), ("calls", 99.0, 1.0)]);
        let usage = usage_with_measures(&[("usd", 0.42)]);
        assert!((compute_cost(&scaled, &usage) - 0.21).abs() < 1e-12);
    }

    #[test]
    fn usd_rule_without_a_usd_measure_falls_back_to_the_rule_sum() {
        let p = price(&[("calls", 0.5, 1.0), ("usd", 1.0, 1.0)]);
        let usage = usage_with_measures(&[("calls", 1.0)]);
        assert!((compute_cost(&p, &usage) - 0.5).abs() < 1e-12);
        // Token rules without a usd rule keep today's sum (openrouter-style rows).
        let tokens = price(&[
            ("input_tokens", 1.0, 1000.0),
            ("output_tokens", 2.0, 1000.0),
        ]);
        let usage = usage_with_measures(&[("usd", 99.0)]);
        assert!((compute_cost(&tokens, &usage) - 2.0).abs() < 1e-12);
    }

    #[test]
    fn detail_tokens_are_carved_out_of_the_base_when_priced_separately() {
        // output 500 = 460 text + 40 reasoning; output 4.761/M, reasoning 2.645/M (D336).
        let p = price(&[
            ("input_tokens", 0.25, 1_000_000.0),
            ("output_tokens", 4.761, 1_000_000.0),
            ("reasoning_tokens", 2.645, 1_000_000.0),
        ]);
        let usage = usage_with_measures(&[("reasoning_tokens", 40.0)]);
        let expected = 1000.0 * 0.25 / 1e6 + 460.0 * 4.761 / 1e6 + 40.0 * 2.645 / 1e6;
        assert!((compute_cost(&p, &usage) - expected).abs() < 1e-12);
        // Without a reasoning rule the whole completion bills at the output rate.
        let plain = price(&[
            ("input_tokens", 0.25, 1_000_000.0),
            ("output_tokens", 4.761, 1_000_000.0),
        ]);
        let expected = 1000.0 * 0.25 / 1e6 + 500.0 * 4.761 / 1e6;
        assert!((compute_cost(&plain, &usage) - expected).abs() < 1e-12);
    }

    #[test]
    fn audio_and_image_detail_tokens_are_subtracted_from_their_base_counters() {
        let p = price(&[
            ("input_tokens", 0.25, 1_000_000.0),
            ("audio_input_tokens", 0.5, 1_000_000.0),
            ("image_tokens", 1.5, 1_000_000.0),
            ("output_tokens", 4.761, 1_000_000.0),
            ("audio_output_tokens", 12.0, 1_000_000.0),
            ("image_output_tokens", 0.3174, 1_000_000.0),
        ]);
        let mut usage = usage_with_measures(&[
            ("audio_input_tokens", 200.0),
            ("image_tokens", 100.0),
            ("audio_output_tokens", 50.0),
            ("image_output_tokens", 25.0),
        ]);
        usage.input_tokens = 1000;
        usage.output_tokens = 200;
        // input base 1000 - 200 - 100 = 700; output base 200 - 50 - 25 = 125.
        let expected = (700.0 * 0.25
            + 200.0 * 0.5
            + 100.0 * 1.5
            + 125.0 * 4.761
            + 50.0 * 12.0
            + 25.0 * 0.3174)
            / 1e6;
        assert!((compute_cost(&p, &usage) - expected).abs() < 1e-12);
        // A detail measure larger than its base clamps the base at zero (never negative).
        let mut oversized = usage_with_measures(&[("audio_input_tokens", 5000.0)]);
        oversized.input_tokens = 1000;
        oversized.output_tokens = 0;
        let p2 = price(&[
            ("input_tokens", 0.25, 1_000_000.0),
            ("audio_input_tokens", 0.5, 1_000_000.0),
        ]);
        let expected = (5000.0 * 0.5) / 1e6;
        assert!((compute_cost(&p2, &oversized) - expected).abs() < 1e-12);
    }

    #[test]
    fn usage_round_trips_json_and_measures_shape() {
        let value = json!({
            "input_tokens": 1, "output_tokens": 2, "cached_input_tokens": 3,
            "measures": {"seconds": 3}
        });
        let usage = Usage::from_json(&value);
        assert_eq!(usage.input_tokens, 1);
        assert_eq!(usage.output_tokens, 2);
        assert_eq!(usage.cached_tokens_in, 3);
        assert_eq!(usage.measures_json(), json!({"measures": {"seconds": 3.0}}));
        assert_eq!(Usage::default().measures_json(), json!({"measures": {}}));
    }
}
