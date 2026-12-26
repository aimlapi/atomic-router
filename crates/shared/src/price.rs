//! Price descriptors and the one `sort_price` function (data-shapes §3, D62, D86).

use serde::{Deserialize, Serialize};

use crate::surface::Surface;

/// `sort_price` sentinel for a price with no rule matching the surface's canonical usage.
pub const SORT_PRICE_NONE: f64 = 1e30;

/// One rate rule: `measure` costs `rate` USD per `per` units.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PriceRule {
    pub measure: String,
    pub rate: f64,
    pub per: f64,
}

/// A price descriptor: `{"currency":"USD","rules":[…]}` (data-shapes §3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Price {
    pub currency: String,
    pub rules: Vec<PriceRule>,
}

/// The canonical usage of a surface used by `sort_price` (data-shapes §3).
pub fn canonical_usage(surface: Surface) -> &'static [(&'static str, f64)] {
    match surface {
        Surface::Chat => &[("input_tokens", 1000.0), ("output_tokens", 1000.0)],
        Surface::Embedding => &[("input_tokens", 1000.0)],
        Surface::Decision => &[("requests", 1.0)],
        Surface::AudioTts | Surface::AudioStt | Surface::Realtime => &[("seconds", 60.0)],
        Surface::Tool | Surface::Media => &[("calls", 1.0)],
    }
}

/// Whether `price` is zero-priced: no rule has a positive rate (`per > 0`, `rate > 0`), so
/// the descriptor costs 0 for every usage (a zero-rate rule or no rules). A positive
/// non-canonical rule (e.g. Hirebase/Monid `usd`) still counts as priced (D62, D245).
pub fn is_zero_price(price: &Price) -> bool {
    !price
        .rules
        .iter()
        .any(|rule| rule.per > 0.0 && rule.rate > 0.0)
}

/// USD per canonical call for `surface`; [`SORT_PRICE_NONE`] when no rule matches (sorts last).
pub fn sort_price(surface: Surface, price: &Price) -> f64 {
    let mut matched = false;
    let mut total = 0.0;
    for (measure, quantity) in canonical_usage(surface) {
        for rule in &price.rules {
            if rule.measure == *measure && rule.per > 0.0 {
                total += quantity * rule.rate / rule.per;
                matched = true;
            }
        }
    }
    if matched { total } else { SORT_PRICE_NONE }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn chat_sort_price_is_canonical_call_cost() {
        let p = price(&[
            ("input_tokens", 3.0, 1_000_000.0),
            ("output_tokens", 15.0, 1_000_000.0),
        ]);
        let expected = 1000.0 * 3.0 / 1e6 + 1000.0 * 15.0 / 1e6;
        assert!((sort_price(Surface::Chat, &p) - expected).abs() < 1e-12);
    }

    #[test]
    fn canonical_usage_per_surface() {
        let p = price(&[
            ("requests", 0.01, 1.0),
            ("seconds", 0.01, 1.0),
            ("calls", 0.5, 1.0),
            ("input_tokens", 1.0, 1000.0),
        ]);
        assert!((sort_price(Surface::Decision, &p) - 0.01).abs() < 1e-12);
        assert!((sort_price(Surface::AudioTts, &p) - 0.6).abs() < 1e-12);
        assert!((sort_price(Surface::AudioStt, &p) - 0.6).abs() < 1e-12);
        assert!((sort_price(Surface::Realtime, &p) - 0.6).abs() < 1e-12);
        assert!((sort_price(Surface::Tool, &p) - 0.5).abs() < 1e-12);
        assert!((sort_price(Surface::Media, &p) - 0.5).abs() < 1e-12);
        assert!((sort_price(Surface::Embedding, &p) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn zero_price_covers_zero_rate_and_empty_rules() {
        assert!(is_zero_price(&price(&[("calls", 0.0, 1.0)])));
        assert!(is_zero_price(&price(&[])));
        assert!(!is_zero_price(&price(&[("calls", 0.5, 1.0)])));
        // A zero canonical `calls` rate with a positive `usd` rule is still priced; a
        // positive rule with `per <= 0` never charges.
        assert!(!is_zero_price(&price(&[
            ("calls", 0.0, 1.0),
            ("usd", 1.0, 1.0)
        ])));
        assert!(is_zero_price(&price(&[("calls", 1.0, 0.0)])));
    }

    #[test]
    fn no_matching_rule_is_the_sentinel() {
        let p = price(&[("input_tokens", 1.0, 1000.0)]);
        assert_eq!(sort_price(Surface::Decision, &p), SORT_PRICE_NONE);
        assert_eq!(sort_price(Surface::Chat, &price(&[])), SORT_PRICE_NONE);
        // A zero rate that matches is still a matching rule.
        let zero = price(&[("requests", 0.0, 1.0)]);
        assert_eq!(sort_price(Surface::Decision, &zero), 0.0);
    }
}
