//! The version 7 genome as the chain of `feagi-evolutionary` leaves it (nested form), as typed
//! structs. Every struct has a catch-all map for keys it does not name. Those keys are only ever
//! counted and named in the report, never read.

use crate::constants::OLD_MAX_SEED;
use crate::leak::RateLeakBlock;
use feagi_genome::basis::brain_region_ports::PortKind;
use feagi_genome::genome_worker::genome_server::requests::pattern_text::PatternTextElement;
use feagi_io_units::{Frames, Placement};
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
    /// Classifiers by id. Only the ids of their memory areas and their class bindings are read
    pub classifiers: Option<Lenient<BTreeMap<String, ClassifierV7>>>,
    /// Modulators by name
    pub modulators: Option<Lenient<BTreeMap<String, ModulatorV7>>>,
    #[serde(flatten)]
    pub other: CatchAll,
}

/// A value of the type the old core reads, or anything else, which the old core reads as a missing
/// value (`as_u64`, `as_f64`, `as_str`, `as_bool` of `serde_json::Value`). A whole number is read
/// by `u64` only when it is written without a decimal point and is not negative
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum Lenient<T> {
    Value(T),
    Other(IgnoredAny),
}

impl<T> Lenient<T> {
    /// The value, if the old core can read it
    pub fn get(&self) -> Option<&T> {
        match self {
            Lenient::Value(value) => Some(value),
            Lenient::Other(_) => None,
        }
    }
}

/// What a field holds if the old core reads it: its value, else nothing
pub fn read<T: Copy>(field: &Option<Lenient<T>>) -> Option<T> {
    field.as_ref().and_then(Lenient::get).copied()
}

/// Same for text
pub fn read_text(field: &Option<Lenient<String>>) -> Option<&str> {
    field.as_ref().and_then(Lenient::get).map(String::as_str)
}

/// A classifier of the genome, as far as the converter needs it
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ClassifierV7 {
    pub sample_memory_id: Option<Lenient<String>>,
    pub class_memory_id: Option<Lenient<String>>,
    pub class_bindings: Option<Lenient<Vec<ClassBindingV7>>>,
    /// Where it takes its reward from
    pub reward_modulator_ids: Option<ModulatorsV7>,
}

/// One class input of a classifier and the area made for its output
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ClassBindingV7 {
    pub class_area_id: Option<Lenient<String>>,
    pub class_output_area_id: Option<Lenient<String>>,
}

/// What the chain drops, read from the original document
#[derive(Debug, Clone, Default, Deserialize)]
pub struct OriginalHeader {
    pub genome_description: Option<String>,
    pub visualization_voxel_granularity_overrides: Option<IgnoredAny>,
    pub brain_regions: Option<Lenient<BTreeMap<String, Lenient<OriginalRegion>>>>,
}

/// The ports of a region of the original document. The chain takes entries that name no area out of them
#[derive(Debug, Clone, Default, Deserialize)]
pub struct OriginalRegion {
    #[serde(flatten)]
    pub ports: OriginalPorts,
    pub properties: Option<Lenient<OriginalPorts>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct OriginalPorts {
    pub designated_inputs: Option<Lenient<Vec<String>>>,
    pub designated_outputs: Option<Lenient<Vec<String>>>,
    pub port_encoding: Option<Lenient<BTreeMap<String, IgnoredAny>>>,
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
    pub rate_modulated_leak: Option<RateLeakBlock>,
    pub modulators: Option<ModulatorsV7>,
    pub neuron_excitability: Option<f64>,
    pub postsynaptic_current: Option<f64>,
    pub postsynaptic_current_max: Option<f64>,
    pub degeneration: Option<f64>,
    pub psp_uniform_distribution: Option<bool>,
    pub mp_charge_accumulation: Option<bool>,
    pub mp_driven_psp: Option<bool>,
    pub consecutive_fire_cnt_max: Option<f64>,
    pub snooze_length: Option<f64>,
    /// Whether a neuron, once it fired, fires on up to its limit. Only drivers of modulators have it
    pub spike_train: Option<Lenient<bool>>,
    pub is_mem_type: Option<bool>,
    /// Whether visualizers draw the area
    pub visualization: Option<Lenient<bool>>,
    /// Free text of whoever made the area. A number here is the place in a unit, which the cortical id holds
    pub sub_group_id: Option<Lenient<String>>,
    // Memory settings. Each is read the way the old core reads it (`extract_memory_properties`)
    pub temporal_depth: Option<Lenient<u64>>,
    pub init_lifespan: Option<Lenient<u64>>,
    pub lifespan_growth_rate: Option<Lenient<f64>>,
    pub longterm_mem_threshold: Option<Lenient<u64>>,
    pub memory_neuron_cap: Option<Lenient<u64>>,
    pub ltm_eviction: Option<Lenient<String>>,
    /// The old id of the area a twin copies
    pub memory_twin_of: Option<Lenient<String>>,
    pub mp_change_mode: Option<Lenient<String>>,
    pub mp_learning_enabled: Option<Lenient<bool>>,
    pub replay_trigger: Option<Lenient<String>>,
    pub min_window_activity: Option<Lenient<u64>>,
    pub capture_max_bursts: Option<Lenient<u64>>,
    // Sensor and motor settings that the cortical id does not hold
    /// The number of channels
    pub dev_count: Option<Lenient<u64>>,
    pub sensory_hold_last_frame: Option<Lenient<bool>>,
    /// Destination id to the connections to it, in order
    pub cortical_mapping_dst: Option<BTreeMap<String, Vec<ConnectionV7>>>,
    #[serde(flatten)]
    pub other: CatchAll,
}

/// One connection of an area: a rule in the dictionary form, or the old list form
// The rule is the large variant: it holds every key of a connection as read. These are short lived, read once while converting, and a
// Box is not used in the new core's code (`dev_notes.md`)
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum ConnectionV7 {
    Rule(RuleV7),
    /// The list form of older files. Only a feeding rule in it is converted: the old core reads its first entry
    List(Vec<ListEntryV7>),
}

/// One entry of a connection in the list form
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum ListEntryV7 {
    Text(String),
    Other(IgnoredAny),
}

impl ConnectionV7 {
    /// The rule the connection names: `morphology_id`, or the first entry of the list form if it is text
    pub fn rule_name(&self) -> Option<&str> {
        match self {
            ConnectionV7::Rule(rule) => rule.morphology_id.as_deref(),
            ConnectionV7::List(entries) => match entries.first() {
                Some(ListEntryV7::Text(text)) => Some(text.as_str()),
                _ => None,
            },
        }
    }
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
    // The plasticity keys, each as the old core reads it (`register_stdp_mapping_for_rule`, `connectome_manager.rs`)
    pub plasticity_mode: Option<Lenient<String>>,
    /// Whole or fractional, read as the old core casts it
    pub plasticity_window: Option<Lenient<f64>>,
    pub plasticity_constant: Option<Lenient<f64>>,
    pub ltp_multiplier: Option<Lenient<f64>>,
    pub ltd_multiplier: Option<Lenient<f64>>,
    /// The old core reads this one as an unsigned whole number only
    pub eligibility_decay_bursts: Option<Lenient<OldCoreNumber>>,
    pub plasticity_eta: Option<Lenient<f64>>,
    pub max_weight: Option<Lenient<f64>>,
    pub one_sided_firing: Option<Lenient<String>>,
    pub classifier_instance_reward: Option<Lenient<String>>,
    pub reward_source_area: Option<Lenient<String>>,
    pub punishment_source_area: Option<Lenient<String>>,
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

/// The modulators that an area, a connection or a classifier names: a list, or something else the step does not read
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum ModulatorsV7 {
    List(Vec<ListEntryV7>),
    /// The old core reads this as no list
    Other(IgnoredAny),
}

/// One modulator of the genome, by its name (`modulators.rs` of `feagi-evolutionary`)
#[derive(Debug, Clone, Deserialize)]
pub struct ModulatorV7 {
    #[serde(rename = "type")]
    pub kind: Option<Lenient<String>>,
    pub magnitude_percent: Option<Lenient<f64>>,
    pub effect_duration_bursts: Option<Lenient<u64>>,
    pub rest_bursts: Option<Lenient<u64>>,
    pub graded: Option<Lenient<bool>>,
    pub full_scale_potential: Option<Lenient<f64>>,
    pub driver_cortical_id: Option<Lenient<String>>,
    /// Only a forget has one, and that kind isn't carried
    pub recency_window_bursts: Option<Lenient<u64>>,
    #[serde(flatten)]
    pub other: CatchAll,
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
    pub designated_inputs: Option<Vec<String>>,
    pub designated_outputs: Option<Vec<String>>,
    pub port_encoding: Option<BTreeMap<String, PortEncodingV7>>,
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
    pub designated_inputs: Option<Vec<String>>,
    pub designated_outputs: Option<Vec<String>>,
    pub port_encoding: Option<BTreeMap<String, PortEncodingV7>>,
    #[serde(flatten)]
    pub other: CatchAll,
}

/// The signal type of one port. Anything else than this shape refuses the file, as the old core does
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortEncodingV7 {
    pub kind: Option<PortKind>,
    pub signed: Option<bool>,
    pub frame: Option<Frames>,
    pub positioning: Option<Placement>,
    pub source: PortSourceV7,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PortSourceV7 {
    Wiring,
    Author,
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
    /// Pairs of a source pattern and a destination pattern, axes as written. Read by the new core's own bridge (`PatternTextElement`), the same texts
    /// as the old core's loader reads
    pub patterns: Option<Vec<(Vec<PatternTextElement>, Vec<PatternTextElement>)>>,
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
        assert_eq!(pairs[0].0[0], PatternTextElement::Text("*".to_string()));
        assert_eq!(pairs[0].0[1], PatternTextElement::Number(1));
        assert!(matches!(pairs[0].1[2], PatternTextElement::Unreadable(_)));
    }
}
