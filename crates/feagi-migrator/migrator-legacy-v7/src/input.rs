//! The version 7 genome as the chain of `feagi-evolutionary` leaves it (nested form), as typed
//! structs. Every struct has a catch-all map for keys it does not name. Those keys are only ever
//! counted and named in the report, never read.

use crate::constants::OLD_MAX_SEED;
use feagi_genome::basis::cortical_mapping::voxel_to_voxel::legacy_pattern::LegacyPatternElement;
use serde::Deserialize;
use serde::de::IgnoredAny;
use std::collections::BTreeMap;

/// Keys no struct names, by key. The value is never read
pub type CatchAll = BTreeMap<String, IgnoredAny>;

//region Document

/// The whole genome
#[derive(Debug, Clone, Deserialize)]
pub struct GenomeV7 {
    pub genome_id: Option<String>,
    pub genome_title: Option<String>,
    pub genome_schema_version: Option<u32>,
    #[serde(default)]
    pub blueprint: BTreeMap<String, AreaV7>,
    #[serde(default)]
    pub brain_regions: BTreeMap<String, RegionV7>,
    pub brain_regions_root: Option<String>,
    #[serde(default)]
    pub neuron_morphologies: BTreeMap<String, MorphologyV7>,
    pub physiology: Option<PhysiologyV7>,
    #[serde(flatten)]
    pub other: CatchAll,
}

/// The two keys the chain drops from flat files, read from the original document
#[derive(Debug, Clone, Default, Deserialize)]
pub struct OriginalHeader {
    pub genome_description: Option<String>,
    pub visualization_voxel_granularity_overrides: Option<IgnoredAny>,
}

/// Run settings of the genome
#[derive(Debug, Clone, Deserialize)]
pub struct PhysiologyV7 {
    /// Seconds per burst
    pub simulation_timestep: Option<f64>,
    /// The older name of the same setting
    pub burst_delay: Option<f64>,
    #[serde(flatten)]
    pub other: CatchAll,
}

//endregion

//region Areas

/// One cortical area of the blueprint
#[derive(Debug, Clone, Deserialize)]
pub struct AreaV7 {
    pub cortical_name: Option<String>,
    pub block_boundaries: Option<Vec<i64>>,
    pub per_voxel_neuron_cnt: Option<f64>,
    pub relative_coordinate: Option<Vec<i64>>,
    #[serde(rename = "2d_coordinate")]
    pub coordinate_2d: Option<Vec<i64>>,
    pub refractory_period: Option<f64>,
    pub firing_threshold: Option<f64>,
    pub firing_threshold_limit: Option<f64>,
    pub firing_threshold_increment_x: Option<f64>,
    pub firing_threshold_increment_y: Option<f64>,
    pub firing_threshold_increment_z: Option<f64>,
    pub leak_coefficient: Option<f64>,
    pub leak_variability: Option<f64>,
    pub neuron_constant_leak: Option<f64>,
    pub rate_modulated_leak: Option<IgnoredAny>,
    pub neuron_excitability: Option<f64>,
    pub postsynaptic_current: Option<f64>,
    pub postsynaptic_current_max: Option<f64>,
    pub degeneration: Option<f64>,
    pub psp_uniform_distribution: Option<bool>,
    pub mp_charge_accumulation: Option<bool>,
    pub mp_driven_psp: Option<bool>,
    pub consecutive_fire_cnt_max: Option<f64>,
    pub snooze_length: Option<f64>,
    pub is_mem_type: Option<bool>,
    /// Destination id to the connections to it, in order
    pub cortical_mapping_dst: Option<BTreeMap<String, Vec<ConnectionV7>>>,
    #[serde(flatten)]
    pub other: CatchAll,
}

/// One connection of an area: a rule in the dictionary form, or the old list form
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum ConnectionV7 {
    Rule(RuleV7),
    /// The list form of older files. Not converted
    List(Vec<IgnoredAny>),
}

/// A number of a connection that the old core reads as an unsigned whole number only
/// (`serde_json::Value::as_u64`). It treats a fraction, a negative number and one written with a
/// decimal point, like `3.0`, as if the field was missing
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(untagged)]
pub enum OldCoreNumber {
    Whole(u64),
    Other(f64),
}

impl OldCoreNumber {
    /// What the old core reads, if anything
    pub fn whole(self) -> Option<u64> {
        match self {
            OldCoreNumber::Whole(value) => Some(value),
            OldCoreNumber::Other(_) => None,
        }
    }
}

/// A connection in the dictionary form (the fields of `mapping_rule_schema.rs`)
#[derive(Debug, Clone, Deserialize)]
pub struct RuleV7 {
    pub morphology_id: Option<String>,
    #[serde(rename = "postSynapticCurrent_multiplier")]
    pub post_synaptic_current_multiplier: Option<f64>,
    pub synaptic_delay_bursts: Option<OldCoreNumber>,
    pub synapse_attractivity: Option<OldCoreNumber>,
    pub plasticity_flag: Option<bool>,
    pub modulators: Option<ModulatorsV7>,
    pub seed: Option<SeedV7>,
    #[serde(flatten)]
    pub other: CatchAll,
}

//endregion

//region Regions

/// The seed of a randomizer connection
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum SeedV7 {
    Whole(u64),
    Decimal(f64),
    /// Not a number from 0. The old core draws a new seed for it
    Other(IgnoredAny),
}

impl SeedV7 {
    /// The seed the old core uses, if it can use this one (`rule_seed`, `feagi-evolutionary` `randomizer_seed.rs`)
    pub fn usable(&self) -> Option<u64> {
        match *self {
            SeedV7::Whole(seed) => Some(seed),
            SeedV7::Decimal(seed) if seed >= 0.0 && seed.fract() == 0.0 && seed <= OLD_MAX_SEED as f64 => Some(seed as u64),
            SeedV7::Decimal(_) | SeedV7::Other(_) => None,
        }
    }
}

/// The modulators of a connection: a list, or something else the step does not read
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum ModulatorsV7 {
    List(Vec<IgnoredAny>),
    Other(IgnoredAny),
}

/// One brain region
#[derive(Debug, Clone, Deserialize)]
pub struct RegionV7 {
    pub region_id: Option<String>,
    #[serde(alias = "title")]
    pub name: Option<String>,
    #[serde(default, alias = "areas")]
    pub cortical_areas: Vec<String>,
    #[serde(default)]
    pub properties: RegionPropertiesV7,
    #[serde(flatten)]
    pub other: CatchAll,
}

/// The properties of a region
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RegionPropertiesV7 {
    pub parent_region_id: Option<String>,
    pub coordinate_2d: Option<Vec<i64>>,
    pub coordinate_3d: Option<Vec<i64>>,
    pub description: Option<String>,
    #[serde(flatten)]
    pub other: CatchAll,
}

//endregion

//region Morphologies

/// One morphology (a "connectivity rule" of the old core)
#[derive(Debug, Clone, Deserialize)]
pub struct MorphologyV7 {
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub parameters: Option<MorphologyParametersV7>,
    #[serde(flatten)]
    pub other: CatchAll,
}

impl MorphologyV7 {
    /// The type, and whether it was inferred. When `type` is missing the old core works it out from
    /// the parameters (`infer_morphology_type_from_params`, `feagi-evolutionary` `genome/converter.rs`):
    /// vectors, then patterns, then `src_seed` (composite), then empty or `function` (functions); no
    /// parameters at all means functions. A type that is present is used as written, known or not.
    /// None if there is no type and the parameters name none
    pub fn kind_and_inferred(&self) -> Option<(&str, bool)> {
        if let Some(kind) = self.kind.as_deref() {
            return Some((kind, false));
        }
        let inferred = match &self.parameters {
            None => crate::constants::OLD_TYPE_FUNCTIONS,
            Some(parameters) if parameters.vectors.is_some() => crate::constants::OLD_TYPE_VECTORS,
            Some(parameters) if parameters.patterns.is_some() => crate::constants::OLD_TYPE_PATTERNS,
            Some(parameters) if parameters.other.contains_key("src_seed") => crate::constants::OLD_TYPE_COMPOSITE,
            Some(parameters) if parameters.other.is_empty() || parameters.other.contains_key("function") => crate::constants::OLD_TYPE_FUNCTIONS,
            Some(_) => return None,
        };
        Some((inferred, true))
    }
}

/// The parameters of a morphology, whichever kind it is
#[derive(Debug, Clone, Default, Deserialize)]
pub struct MorphologyParametersV7 {
    /// Pairs of a source pattern and a destination pattern, axes as written. Read by the new core's own bridge (`LegacyPatternElement`), the same texts
    /// as the old core's loader reads
    pub patterns: Option<Vec<(Vec<LegacyPatternElement>, Vec<LegacyPatternElement>)>>,
    pub vectors: Option<Vec<Vec<i64>>>,
    #[serde(flatten)]
    pub other: CatchAll,
}

//endregion

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_morphology_reads_patterns_as_written() {
        let morphology: MorphologyV7 = serde_json::from_str(r#"{"type": "patterns", "parameters": {"patterns": [[["*", 1, "?-1:?+1"], ["?", "2..3", 0.5]]]}}"#).expect("a morphology");
        let pairs = morphology.parameters.and_then(|parameters| parameters.patterns).expect("patterns");
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].0[0], LegacyPatternElement::Text("*".to_string()));
        assert_eq!(pairs[0].0[1], LegacyPatternElement::Number(1));
        assert!(matches!(pairs[0].1[2], LegacyPatternElement::Unreadable(_)));
    }
}
