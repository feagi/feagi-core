// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

/*!
Per-rule seed of the `randomizer` connectivity rule.

The seed is stored on the mapping rule itself (`"seed": <unsigned integer>`), not derived from
area ids: amalgamation gives areas new ids, and the draw must stay the same. A `randomizer` rule
that has no seed receives one, once, at genome load and at rule creation or update; after that
the seed is plain rule data and is written back on save and travels with export, region
download and amalgamation.

Seeds stay below 2^53 so that JSON clients that read numbers as doubles keep them exact.
*/

use crate::RuntimeGenome;
use serde_json::{json, Map, Value};

/// Morphology id of the rule that connects each source neuron to one random destination voxel.
pub const RANDOMIZER_MORPHOLOGY_ID: &str = "randomizer";

/// Key of the seed on a dict-format mapping rule.
pub const RULE_SEED_KEY: &str = "seed";

/// Largest seed this module generates (2^53 - 1, the largest integer a double holds exactly).
pub const MAX_GENERATED_RULE_SEED: u64 = (1u64 << 53) - 1;

/// True when `rule` is a dict-format `randomizer` rule.
pub fn is_randomizer_rule(rule: &Map<String, Value>) -> bool {
    rule.get("morphology_id").and_then(|v| v.as_str()) == Some(RANDOMIZER_MORPHOLOGY_ID)
}

/// The seed stored on `rule`, when it holds a valid unsigned integer.
///
/// A whole-number float (a client that wrote `12.0`) is accepted.
pub fn rule_seed(rule: &Map<String, Value>) -> Option<u64> {
    let value = rule.get(RULE_SEED_KEY)?;
    if let Some(seed) = value.as_u64() {
        return Some(seed);
    }
    let float = value.as_f64()?;
    (float >= 0.0 && float.fract() == 0.0 && float <= MAX_GENERATED_RULE_SEED as f64)
        .then_some(float as u64)
}

/// A fresh seed from the platform random source.
pub fn generate_rule_seed() -> u64 {
    crate::random::random_u64() & MAX_GENERATED_RULE_SEED
}

/// Give a `randomizer` rule a seed when it has none (or an invalid one).
///
/// Returns true when the rule was changed. Rules of other morphologies are never touched.
pub fn ensure_randomizer_seed(rule: &mut Map<String, Value>) -> bool {
    if !is_randomizer_rule(rule) || rule_seed(rule).is_some() {
        return false;
    }
    rule.insert(RULE_SEED_KEY.to_string(), json!(generate_rule_seed()));
    true
}

/// [`ensure_randomizer_seed`] over a list of rules. Returns how many rules received a seed.
pub fn ensure_randomizer_seeds_in_rules(rules: &mut [Value]) -> usize {
    rules
        .iter_mut()
        .filter_map(Value::as_object_mut)
        .map(ensure_randomizer_seed)
        .filter(|changed| *changed)
        .count()
}

/// Seed every unseeded `randomizer` rule in a genome. Returns how many rules received a seed.
pub fn ensure_randomizer_seeds_in_genome(genome: &mut RuntimeGenome) -> usize {
    let mut seeded = 0;
    for area in genome.cortical_areas.values_mut() {
        let Some(Value::Object(dstmap)) = area.properties.get_mut("cortical_mapping_dst") else {
            continue;
        };
        for rules in dstmap.values_mut() {
            if let Value::Array(rules) = rules {
                seeded += ensure_randomizer_seeds_in_rules(rules);
            }
        }
    }
    if seeded > 0 {
        tracing::info!(
            target: "feagi-evo",
            "[GENOME-LOAD] gave {} randomizer rule(s) a seed",
            seeded
        );
    }
    seeded
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    #[test]
    fn unseeded_randomizer_rule_gets_a_seed_once() {
        let mut r = rule(json!({"morphology_id": "randomizer"}));
        assert!(ensure_randomizer_seed(&mut r));
        let seed = rule_seed(&r).expect("seed stored");
        assert!(seed <= MAX_GENERATED_RULE_SEED);
        assert!(!ensure_randomizer_seed(&mut r));
        assert_eq!(rule_seed(&r), Some(seed));
    }

    #[test]
    fn existing_seed_is_kept_and_other_morphologies_are_untouched() {
        let mut seeded = rule(json!({"morphology_id": "randomizer", "seed": 42}));
        assert!(!ensure_randomizer_seed(&mut seeded));
        assert_eq!(rule_seed(&seeded), Some(42));

        let mut other = rule(json!({"morphology_id": "projector"}));
        assert!(!ensure_randomizer_seed(&mut other));
        assert!(!other.contains_key(RULE_SEED_KEY));
    }

    #[test]
    fn invalid_seed_is_replaced() {
        let mut r = rule(json!({"morphology_id": "randomizer", "seed": "abc"}));
        assert!(ensure_randomizer_seed(&mut r));
        assert!(rule_seed(&r).is_some());
        let mut negative = rule(json!({"morphology_id": "randomizer", "seed": -3}));
        assert!(ensure_randomizer_seed(&mut negative));
    }

    #[test]
    fn whole_number_float_seed_is_accepted() {
        let r = rule(json!({"morphology_id": "randomizer", "seed": 12.0}));
        assert_eq!(rule_seed(&r), Some(12));
    }
}
