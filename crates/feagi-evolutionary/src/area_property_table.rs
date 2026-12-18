// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

/*!
Single source of truth for the per-area properties a genome file stores.

Both converters derive from [`AREA_PROPERTIES`]: `converter_hierarchical_to_flat` (save) writes
`<prefix>-<scope>-<suffix>` for each entry, and `converter_flat_full` (load) reads the same
suffix back into the same key. A suffix therefore cannot differ between the two directions.

Aliases: the live area, the HTTP/DTO layer and the genome parser name some settings differently
(for example `snooze_period` live, `snooze_length` in the genome). [`normalize_area_aliases`]
folds every alias onto the one stored key, so the saver finds the value whichever name set it.

Legacy suffixes: older files may carry a different type letter for the same property. The loader
accepts them; the saver writes only `suffix`.
*/

use serde_json::Value;
use std::collections::HashMap;

/// One genome-file area property.
pub struct AreaProperty {
    /// Stored (genome) key on the area.
    pub key: &'static str,
    /// Canonical flat suffix the saver writes (property name plus type letter).
    pub suffix: &'static str,
    /// Flat scope: `cx` (cortical) or `nx` (neuron).
    pub scope: &'static str,
    /// Older suffixes the loader still accepts for this property.
    pub legacy_suffixes: &'static [&'static str],
    /// Other names for the same setting, highest priority first (live names win over `key`).
    pub aliases: &'static [&'static str],
    /// Key the loader fills from this suffix when it differs from `key`.
    pub load_key: &'static str,
}

const fn p(key: &'static str, suffix: &'static str, scope: &'static str) -> AreaProperty {
    AreaProperty {
        key,
        suffix,
        scope,
        legacy_suffixes: &[],
        aliases: &[],
        load_key: key,
    }
}

/// Properties both converters handle as plain values (the dstmap, coordinates, 2D coordinates,
/// block boundaries, location type and rate-modulated leak have their own handling).
pub const AREA_PROPERTIES: &[AreaProperty] = &[
    AreaProperty {
        aliases: &["neurons_per_voxel"],
        ..p("per_voxel_neuron_cnt", "_n_cnt-i", "cx")
    },
    AreaProperty {
        aliases: &["visible"],
        ..p("visualization", "gd_vis-b", "cx")
    },
    p("cortical_name", "__name-t", "cx"),
    p("synapse_attractivity", "synatt-f", "cx"),
    p("postsynaptic_current", "pstcr_-f", "nx"),
    p("postsynaptic_current_max", "pstcrm-f", "nx"),
    p("firing_threshold", "fire_t-f", "nx"),
    p("firing_threshold_increment_x", "ftincx-f", "nx"),
    p("firing_threshold_increment_y", "ftincy-f", "nx"),
    p("firing_threshold_increment_z", "ftincz-f", "nx"),
    p("firing_threshold_limit", "fthlim-f", "nx"),
    p("refractory_period", "refrac-i", "nx"),
    p("leak_coefficient", "leak_c-f", "nx"),
    p("leak_variability", "leak_v-f", "nx"),
    p("neuron_constant_leak", "leak_k-f", "nx"),
    AreaProperty {
        aliases: &[
            "consecutive_fire_limit",
            "consecutive_fire_count",
            "neuron_consecutive_fire_count",
        ],
        ..p("consecutive_fire_cnt_max", "c_fr_c-i", "nx")
    },
    // Canonical suffix is the integer form the saver has always written; files written with the
    // float suffix `snooze-f` still load.
    AreaProperty {
        legacy_suffixes: &["snooze-f"],
        aliases: &["snooze_period", "neuron_snooze_period"],
        ..p("snooze_length", "snooze-i", "nx")
    },
    // The loader files `_group-t` under `cortical_group` (the area classification).
    AreaProperty {
        load_key: "cortical_group",
        ..p("group_id", "_group-t", "cx")
    },
    AreaProperty {
        aliases: &["sub_group"],
        ..p("sub_group_id", "subgrp-t", "cx")
    },
    p("degeneration", "de_gen-f", "cx"),
    p(
        feagi_structures::genomic::cortical_area::PSP_UNIFORM_DISTRIBUTION_KEY,
        "pspuni-b",
        "cx",
    ),
    p("mp_charge_accumulation", "mp_acc-b", "nx"),
    p("mp_driven_psp", "mp_psp-b", "nx"),
    p("is_mem_type", "memory-b", "cx"),
    p("longterm_mem_threshold", "mem__t-i", "cx"),
    p("lifespan_growth_rate", "mem_gr-i", "cx"),
    p("init_lifespan", "mem_ls-i", "cx"),
    p("temporal_depth", "tmpdpt-i", "cx"),
    p("mp_learning_enabled", "mplrn-b", "cx"),
    p("mp_change_mode", "mpchg-t", "cx"),
    p("mp_delta_quantization", "mpdlq-f", "cx"),
    p("mp_ratio_quantization", "mprtq-f", "cx"),
    p("min_window_activity", "mnwin-i", "cx"),
    p("scan_skip_density", "scnsk-f", "cx"),
    p("memory_neuron_cap", "memcap-i", "cx"),
    p("ltm_eviction", "ltmevc-t", "cx"),
    p("replay_trigger", "rplytr-t", "cx"),
    p("capture_max_bursts", "capmxb-i", "cx"),
    p("neuron_excitability", "excite-f", "nx"),
    p("dev_count", "devcnt-i", "cx"),
    p("memory_twin_of", "twinrf-t", "cx"),
    p("burst_engine_active", "brsten-b", "cx"),
    p("spike_train", "spktrn-b", "cx"),
    p("modulators", "modls-d", "cx"),
    p("sensory_hold_last_frame", "snhold-b", "cx"),
    p("io_plate_id", "ioplid-t", "cx"),
];

/// Flat suffixes the loader reads that the saver writes through its own handling (coordinates,
/// boundaries, location type, dstmap, rate-modulated leak): `(suffix, hierarchical key)`.
pub const LOAD_ONLY_SUFFIXES: &[(&str, &str)] = &[
    ("rcordx-i", "relative_coordinate"),
    ("rcordy-i", "relative_coordinate"),
    ("rcordz-i", "relative_coordinate"),
    ("2dcorx-i", "2d_coordinate"),
    ("2dcory-i", "2d_coordinate"),
    ("___bbx-i", "block_boundaries"),
    ("___bby-i", "block_boundaries"),
    ("___bbz-i", "block_boundaries"),
    ("__rand-b", "location_generation_type"),
    ("dstmap-d", "cortical_mapping_dst"),
    ("hmlk-d", "rate_modulated_leak"),
];

/// Loader lookup: flat suffix (canonical and legacy) to the hierarchical key it fills.
pub fn load_suffix_map() -> HashMap<String, String> {
    let mut map = HashMap::new();
    for spec in AREA_PROPERTIES {
        map.insert(spec.suffix.to_string(), spec.load_key.to_string());
        for legacy in spec.legacy_suffixes {
            map.insert((*legacy).to_string(), spec.load_key.to_string());
        }
    }
    for (suffix, key) in LOAD_ONLY_SUFFIXES {
        map.insert((*suffix).to_string(), (*key).to_string());
    }
    map
}

/// Fold every alias onto the stored key. Live names win over the stored key because they are
/// what runs and what runtime updates change. Aliases stay in the map (readers still use them).
pub fn normalize_area_aliases(properties: &mut HashMap<String, Value>) {
    for spec in AREA_PROPERTIES {
        for alias in spec.aliases {
            if let Some(value) = properties.get(*alias).cloned() {
                properties.insert(spec.key.to_string(), value);
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::converter_flat_full::convert_flat_to_hierarchical_full;
    use crate::converter_hierarchical_to_flat::convert_properties_to_flat;
    use serde_json::json;
    use std::collections::HashSet;

    const PREFIX: &str = "_____10c-AREA1";

    /// A non-default value of the right kind for each suffix type letter.
    fn sample(spec: &AreaProperty, n: usize) -> Value {
        match spec.suffix.rsplit('-').next().unwrap() {
            "i" => json!(7 + n as u64),
            "f" => json!(0.25 + n as f64),
            "b" => json!(true),
            "d" => json!({"k": n}),
            _ => json!(format!("v{n}")),
        }
    }

    fn save(properties: &HashMap<String, Value>) -> serde_json::Map<String, Value> {
        let mut blueprint = serde_json::Map::new();
        convert_properties_to_flat(PREFIX, properties, &mut blueprint, false).unwrap();
        blueprint
    }

    fn load(blueprint: serde_json::Map<String, Value>) -> Value {
        let flat = json!({ "blueprint": Value::Object(blueprint) });
        let hier = convert_flat_to_hierarchical_full(&flat).unwrap();
        hier["blueprint"]["AREA1"].clone()
    }

    #[test]
    fn every_property_round_trips_save_then_load() {
        let mut properties = HashMap::new();
        let mut expected = Vec::new();
        for (n, spec) in AREA_PROPERTIES.iter().enumerate() {
            let value = sample(spec, n);
            properties.insert(spec.key.to_string(), value.clone());
            expected.push((spec.load_key, value));
        }
        // `group_id` loads as `cortical_group`; the saver lets `cortical_group` win the shared
        // suffix, so set both to the same value as a real area does.
        let group = properties["group_id"].clone();
        properties.insert("cortical_group".to_string(), group);

        let loaded = load(save(&properties));
        for (key, value) in expected {
            assert_eq!(loaded[key], value, "property {key} lost in save/load");
        }
    }

    #[test]
    fn suffixes_are_unique_and_legacy_suffixes_do_not_collide() {
        let mut seen = HashSet::new();
        for spec in AREA_PROPERTIES {
            for suffix in std::iter::once(spec.suffix).chain(spec.legacy_suffixes.iter().copied()) {
                assert!(seen.insert(suffix), "suffix {suffix} appears twice");
            }
        }
        for (suffix, _) in LOAD_ONLY_SUFFIXES {
            assert!(seen.insert(suffix), "suffix {suffix} appears twice");
        }
    }

    #[test]
    fn every_alias_survives_save_then_load() {
        for spec in AREA_PROPERTIES {
            for alias in spec.aliases {
                let mut properties = HashMap::new();
                let value = sample(spec, 3);
                properties.insert((*alias).to_string(), value.clone());
                let loaded = load(save(&properties));
                assert_eq!(
                    loaded[spec.load_key], value,
                    "value set through alias {alias} lost for {}",
                    spec.key
                );
            }
        }
    }

    #[test]
    fn live_alias_wins_over_stale_stored_key() {
        let mut properties = HashMap::new();
        properties.insert("snooze_length".to_string(), json!(0));
        properties.insert("snooze_period".to_string(), json!(5));
        assert_eq!(load(save(&properties))["snooze_length"], 5);
    }

    #[test]
    fn legacy_float_snooze_suffix_still_loads() {
        let mut blueprint = serde_json::Map::new();
        blueprint.insert(format!("{PREFIX}-nx-snooze-f"), json!(5));
        assert_eq!(load(blueprint)["snooze_length"], 5);
        let mut blueprint = serde_json::Map::new();
        blueprint.insert(format!("{PREFIX}-nx-snooze-i"), json!(6));
        assert_eq!(load(blueprint)["snooze_length"], 6);
    }

    #[test]
    fn saver_writes_only_the_canonical_snooze_suffix() {
        let mut properties = HashMap::new();
        properties.insert("snooze_period".to_string(), json!(5));
        let blueprint = save(&properties);
        assert_eq!(blueprint[&format!("{PREFIX}-nx-snooze-i")], 5);
        assert!(!blueprint.contains_key(&format!("{PREFIX}-nx-snooze-f")));
    }

    #[test]
    fn absent_firing_threshold_saves_the_live_default_of_one() {
        let blueprint = save(&HashMap::new());
        assert_eq!(blueprint[&format!("{PREFIX}-nx-fire_t-f")], json!(1.0));
        let mut properties = HashMap::new();
        properties.insert("firing_threshold".to_string(), json!(0.4));
        assert_eq!(load(save(&properties))["firing_threshold"], json!(0.4));
    }
}
