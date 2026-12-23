//! Cortical area requests: listing, inspecting, creating, cloning, updating, resetting and
//! deleting cortical areas, plus IPU/OPU type metadata and per-voxel / memory-area introspection.
//!
//! Converted (for reference only) from the old `cortical_area` REST endpoints.

use crate::genome_worker::genome_server::requests::change_author::{ChangeAuthorId, ChangeAuthor};
use crate::basis::error_words::ErrorWords;
use super::cortical_mapping::{MappingRule, MappingRuleFieldType, PlasticityNumber};
use super::stub_errors::LegacyStubError;
use feagi_basis::feagi_basis_proc_common::define_request_message_category;
use std::collections::HashMap;
use feagi_basis::neurons::DimensionalCorticalAreaDimensions;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use crate::basis::cortical_unit::RequestError;
use crate::genome_worker::genome_server::requests::unread::{SentBack, Unread, UnknownKeys};

/// An x/y/z triple keyed by axis name (signed, used for positions)
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct CorticalXyzI32 {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

/// An x/y/z triple keyed by axis name (unsigned, used for dimensions)
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct CorticalXyzU32 {
    pub x: u32,
    pub y: u32,
    pub z: u32,
}

impl CorticalXyzU32 {
    pub fn new(x: u32, y: u32, z: u32) -> Self {
        Self {x, y, z}
    }

    pub fn from_dimensions_to_xyzd<FIQ: FeagiIndexQuantization>(dims: DimensionalCorticalAreaDimensions<FIQ::NeuronIndexCountQuant>) -> (Self, u32) {
        let dims = dims.as_slice();
        (CorticalXyzU32 {
            x: dims[0].quant_to_u32_unchecked(),
            y: dims[1].quant_to_u32_unchecked(),
            z: dims[2].quant_to_u32_unchecked(),
        },
         dims[3].quant_to_u32_unchecked()
        )
    }

    pub fn as_arr(&self) -> [u32; 3] {
        [
            self.x,
            self.y,
            self.z
        ]
    }
}

/// Allowed IO coding options for an IPU/OPU cortical unit
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct CorticalIOCodingOptions {
    pub signage_options: Vec<String>,
    pub behavior_options: Vec<String>,
    pub coding_type_options: Vec<String>,
    /// Always empty when given. Being flattened, it also keeps a list from being read as these options
    #[serde(flatten)]
    pub unknown: UnknownKeys,
}

/// The settings of a cortical area that are held elsewhere in the genome
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct CorticalAreaExtraProperties {
    /// ID of each area this one maps to, voxel to voxel, to the rules of the mapping. The rules are those `cortical_mapping/mapping_properties`
    /// gives, and can be sent back to it. The inputs of memory areas are not in it, as they have no such rules
    pub cortical_mapping_dst: HashMap<CorticalIdentifierBase64, Vec<MappingRule>>,
    /// Names of the modulators that act on the area, in the order their effects are combined. Left out if there are none
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modulators: Option<Vec<String>>,
}

/// A mapping rule sent back by an edit of an area: the keys of [`MappingRule`], every whole number read as `f64` so 3.0 is 3
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct SentRule {
    pub morphology_id: String,
    pub morphology_scalar: [f64; 3],
    #[serde(rename = "postSynapticCurrent_multiplier")]
    pub post_synaptic_current_multiplier: f32,
    pub plasticity_flag: bool,
    #[serde(default)]
    pub plasticity_constant: Option<f64>,
    #[serde(default)]
    pub ltp_multiplier: Option<f64>,
    #[serde(default)]
    pub ltd_multiplier: Option<f64>,
    #[serde(default)]
    pub plasticity_window: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modulators: Option<Vec<String>>,
    #[serde(default = "default_sent_delay")]
    pub synaptic_delay_bursts: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plasticity_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eligibility_decay_bursts: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reward_source_area: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub punishment_source_area: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classifier_instance_reward: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_weight: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plasticity_eta: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub one_sided_firing: Option<String>,
    /// Always empty when held. Being flattened, it also keeps a list from being read as a rule
    #[serde(flatten)]
    pub unknown: UnknownKeys,
}

fn default_sent_delay() -> f64 {
    1.0
}

impl SentRule {
    /// Whether this is the rule the area has
    pub(crate) fn is_held(&self, rule: &MappingRule) -> bool {
        let MappingRule {
            morphology_id,
            morphology_scalar,
            post_synaptic_current_multiplier,
            plasticity_flag,
            plasticity_constant,
            ltp_multiplier,
            ltd_multiplier,
            plasticity_window,
            modulators,
            synaptic_delay_bursts,
            plasticity_mode,
            eligibility_decay_bursts,
            reward_source_area,
            punishment_source_area,
            classifier_instance_reward,
            max_weight,
            plasticity_eta,
            one_sided_firing,
        } = rule;
        let number = |held: &Option<PlasticityNumber>| {
            held.map(|held| match held {
                PlasticityNumber::Whole(whole) => whole as f64,
                PlasticityNumber::Decimal(decimal) => decimal,
            })
        };
        self.unknown.0.is_empty()
            && self.morphology_id == *morphology_id
            && self.morphology_scalar == morphology_scalar.map(f64::from)
            && self.post_synaptic_current_multiplier == *post_synaptic_current_multiplier
            && self.plasticity_flag == *plasticity_flag
            && self.plasticity_constant == number(plasticity_constant)
            && self.ltp_multiplier == number(ltp_multiplier)
            && self.ltd_multiplier == number(ltd_multiplier)
            && self.plasticity_window == number(plasticity_window)
            && self.modulators == *modulators
            && self.synaptic_delay_bursts == *synaptic_delay_bursts as f64
            && self.plasticity_mode == *plasticity_mode
            && self.eligibility_decay_bursts == eligibility_decay_bursts.map(|bursts| bursts as f64)
            && self.reward_source_area == *reward_source_area
            && self.punishment_source_area == *punishment_source_area
            && self.classifier_instance_reward == *classifier_instance_reward
            && self.max_weight == *max_weight
            && self.plasticity_eta == *plasticity_eta
            && self.one_sided_firing == *one_sided_firing
    }
}

/// [`CorticalAreaExtraProperties`] sent back. The flattened keys also keep a list from being read as this
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct SentExtraProperties {
    pub cortical_mapping_dst: HashMap<CorticalIdentifierBase64, Vec<SentRule>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modulators: Option<Vec<String>>,
    #[serde(flatten)]
    pub unknown: UnknownKeys,
}

impl SentExtraProperties {
    /// Whether this is what the area has
    pub(crate) fn is_held(&self, now: &CorticalAreaExtraProperties) -> bool {
        let same_rules = |(id, sent): (&CorticalIdentifierBase64, &Vec<SentRule>)| {
            now.cortical_mapping_dst.get(id).is_some_and(|held| {
                sent.len() == held.len() && sent.iter().zip(held).all(|(sent, held)| sent.is_held(held))
            })
        };
        self.unknown.0.is_empty()
            && self.modulators == now.modulators
            && self.cortical_mapping_dst.len() == now.cortical_mapping_dst.len()
            && self.cortical_mapping_dst.iter().all(same_rules)
    }
}

/// What a full memory area does with a new pattern
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum LongTermEviction {
    /// The memory that was seen longest ago goes
    #[serde(rename = "lru")]
    LeastRecentlyUsed,
    /// The new pattern is not stored
    #[serde(rename = "none")]
    Never,
}

/// If a memory area learns from changes of the membrane potential. This core knows of no other value, so a request with one is refused
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) enum MembraneChangeMode {
    #[serde(rename = "none")]
    Never,
}

/// Full properties of one cortical area, as serialized by the old service layer
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct CorticalAreaInfo {
    /// Base64 cortical area ID
    pub cortical_id: CorticalIdentifierBase64,
    /// Human-readable ASCII form of the ID (e.g. "___power")
    pub cortical_id_s: String, // TODO Nuke This?
    /// Internal numerical index
    pub cortical_idx: u32,
    pub cortical_name: String,
    pub cortical_dimensions: [u32; 3],
    pub coordinates_3d: [i32; 3],
    pub coordinates_2d: [i32; 2],
    /// "Sensory", "Motor", "Memory", "Custom", or "Modulator" for the area a modulator made to be its driver
    pub area_type: String,
    /// "IPU", "OPU", "CORE", "CUSTOM", "MEMORY", "MODULATOR"
    pub cortical_group: String,
    /// "sensory", "motor", "memory", "custom", "core"
    pub cortical_type: String,
    pub neuron_count: u64,
    pub synapse_count: u64,
    pub incoming_synapse_count: u64,
    pub outgoing_synapse_count: u64,
    pub visible: bool,
    /// Left out if the area has none
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cortical_sub_group: Option<String>,
    pub neurons_per_voxel: u32,
    pub neuron_post_synaptic_potential: f64,
    pub neuron_post_synaptic_potential_max: f64,
    pub neuron_plasticity_constant: f64,
    pub neuron_degeneracy_coefficient: f64,
    pub neuron_psp_uniform_distribution: bool,
    pub neuron_mp_driven_psp: bool,
    pub neuron_fire_threshold: f64,
    pub neuron_fire_threshold_increment: [f64; 3],
    pub neuron_firing_threshold_limit: f64,
    pub neuron_consecutive_fire_count: u32,
    pub neuron_snooze_period: u32,
    pub neuron_refractory_period: u32,
    pub neuron_leak_coefficient: f64,
    pub neuron_leak_variability: f64,
    pub neuron_mp_charge_accumulation: bool,
    pub neuron_excitability: f64,
    pub neuron_burst_engine_active: bool,
    pub neuron_init_lifespan: u32,
    pub neuron_lifespan_growth_rate: f64,
    pub neuron_longterm_mem_threshold: u32,
    /// Memory areas only
    pub temporal_depth: Option<u32>,
    /// Memory areas only: the most memories, 0 for as many as it has room for
    pub memory_neuron_cap: Option<u32>,
    /// Memory areas only
    pub ltm_eviction: Option<LongTermEviction>,
    /// Memory areas only. Always false, as learning from membrane potentials is not in this core
    pub mp_learning_enabled: Option<bool>,
    /// Memory areas only. Always "none", as learning from changes of the membrane potential is not in this core
    pub mp_change_mode: Option<MembraneChangeMode>,
    pub properties: CorticalAreaExtraProperties,
    /// IPU/OPU only: 4-character subtype (e.g. "isvi"), the key of the unit in `ipu/types` or `opu/types`
    pub cortical_subtype: Option<String>,
    /// IPU/OPU only: "Absolute" or "Incremental", or "Not Applicable" for true / false
    pub encoding_type: Option<String>,
    /// IPU/OPU only: "Linear" or "Fractional", or "Not Applicable" if the coding is not a percentage
    pub encoding_format: Option<String>,
    /// IPU/OPU only: the group, which tells apart units of the same kind
    pub unit_id: Option<u16>,
    /// IPU/OPU only: the number of the area in its unit
    pub subunit_id: Option<u8>,
    /// Legacy alias of unit_id
    pub group_id: Option<u16>,
    pub coding_signage: Option<String>,
    pub coding_behavior: Option<String>,
    pub coding_type: Option<String>,
    pub coding_options: Option<CorticalIOCodingOptions>,
    pub parent_region_id: Option<String>,
    /// IPU/OPU only: number of devices/channels. Null if it is not known, as for some areas of older genomes
    pub dev_count: Option<u32>,
    /// IPU/OPU only: dimensions of a single device/channel. Null if the number of channels is not known or can't share the width evenly
    pub cortical_dimensions_per_device: Option<[u32; 3]>,
    /// Voxel chunk size used by visualizers for very large areas
    pub visualization_voxel_granularity: Option<[u32; 3]>,
    /// Sensor areas only
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensory_hold_last_frame: Option<bool>,
}

/// Geometry and neural parameters of one cortical area, in the shape the Brain Visualizer expects
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct CorticalAreaGeometry {
    pub classifier_role: Option<()>, // TODO
    pub scan_twin: bool, // TODO
    pub sensory_hold_last_frame: Option<()>, // TODO
    pub temporal_depth: Option<()>, // TODO
    pub visualization_voxel_granularity: [u32; 3], // TODO, set to [1,1,1] for now

    pub cortical_id: CorticalIdentifierBase64, // yes this is redundant
    pub cortical_name: String,
    pub cortical_group: String,
    pub cortical_type: String,
    /// Empty string when there is no sub group
    pub cortical_sub_group: String,
    pub coordinates_3d: [i32; 3],
    pub coordinates_2d: [i32; 2],
    pub cortical_dimensions: [u32; 3],
    pub cortical_neuron_per_vox_count: u32,
    pub visualization: bool,
    pub visible: bool,
    /// Same as cortical_dimensions, keyed by axis (backward compatibility)
    pub dimensions: CorticalXyzU32,
    /// Same as coordinates_3d, keyed by axis (backward compatibility)
    pub position: CorticalXyzI32,
    pub neuron_post_synaptic_potential: f64,
    pub neuron_fire_threshold: f64,
    pub neuron_firing_threshold_limit: f64,
    pub plasticity_constant: f64,
    pub degeneration: f64,
    pub leak_coefficient: f64,
    pub refractory_period: u32,
    pub snooze_period: u32,
    pub parent_region_id: String,
}

/// Default placement and size of one sub-unit of an IPU/OPU cortical unit
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct CorticalUnitTopology {
    pub relative_position: [i32; 3],
    pub dimensions: [u32; 3],
}

/// Metadata describing one IPU or OPU cortical type
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct CorticalTypeMetadata {
    /// Friendly name of the cortical unit
    pub description: String,
    /// Supported encodings, e.g. "absolute", "incremental"
    pub encodings: Vec<String>,
    /// Supported formats, e.g. "linear", "fractional" (empty when not applicable)
    pub formats: Vec<String>,
    /// Number of cortical areas the unit is made of
    pub units: u32,
    /// Default resolution [x, y, z]
    pub resolution: Vec<i32>,
    /// e.g. "asymmetric"
    pub structure: String,
    /// Default topology keyed by sub-unit index (stringified in JSON)
    pub unit_default_topology: HashMap<u32, CorticalUnitTopology>,
}

/// Genome memory parameters of a memory cortical area
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct MemoryCorticalAreaParameters {
    pub temporal_depth: u32,
    pub longterm_mem_threshold: u32,
    pub lifespan_growth_rate: f32,
    pub init_lifespan: u32,
    pub mp_learning_enabled: bool,
}

/// One memory of a memory area. Its ages are in bursts
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct MemoryItem {
    /// Its number in the area, from 1. Never given to another memory
    pub number: u64,
    pub is_long_term: bool,
    /// How often its pattern came again after it was formed. Not counted while learning is stopped
    pub times_recalled: u32,
    /// Null if it was never recalled
    pub bursts_since_last_recall: Option<u32>,
    pub bursts_since_formed: u32,
    /// Bursts until it is forgotten, unless it is recalled before. Null if it is long-term
    pub bursts_left: Option<u32>,
}

/// Runtime state reset outcome for one cortical area
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct CorticalAreaResetItem {
    pub cortical_idx: u32,
    pub neurons_reset: u64,
}

/// Weights into one cortical area that were given back their start
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct CorticalAreaResetWeightsItem {
    pub cortical_id: CorticalIdentifierBase64,
    /// Connections into the area that learn
    pub mappings_reset: u64,
    pub synapses_reset: u64,
}

/// A position in 3D, as `[x, y, z]` or as `{"x", "y", "z"}`, which the Brain Visualizer sends from its properties window. Bridges the
/// two forms of the old interface
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum CorticalPosition3d {
    Array([i32; 3]),
    Axes { x: i32, y: i32, z: i32 },
}

impl CorticalPosition3d {
    pub fn as_arr(&self) -> [i32; 3] {
        match self {
            Self::Array(position) => *position,
            Self::Axes { x, y, z } => [*x, *y, *z],
        }
    }
}

/// A whole number that may be written as a fraction, 2.0 for 2. The Brain Visualizer writes every number it has read that way. None if it
/// is not whole, or does not fit
fn whole_number(value: f64) -> Option<u32> {
    let number = value as u32;
    (f64::from(number) == value).then_some(number)
}

/// Reads a [`whole_number`]
fn read_whole_number<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<u32>, D::Error> {
    let value: Option<f64> = serde::Deserialize::deserialize(deserializer)?;
    value.map(|value| whole_number(value).ok_or_else(|| serde::de::Error::custom("not a whole number of 32 bits"))).transpose()
}

/// A [`whole_number`] that may also be written as text, both of which the old interface took. Bridges the two forms of it
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "NumberForm", into = "u32")]
pub struct WrittenNumber(pub u32);

/// How a [`WrittenNumber`] is written
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum NumberForm {
    Number(f64),
    Text(String),
}

impl TryFrom<NumberForm> for WrittenNumber {
    type Error = &'static str;

    fn try_from(form: NumberForm) -> Result<Self, Self::Error> {
        match form {
            NumberForm::Number(number) => whole_number(number),
            NumberForm::Text(text) => text.parse().ok(),
        }
        .map(Self)
        .ok_or("not a whole number of 32 bits")
    }
}

impl From<WrittenNumber> for u32 {
    fn from(number: WrittenNumber) -> Self {
        number.0
    }
}

/// Dimensions, as `[x, y, z]` or as `{"x", "y", "z"}`. Whatever else is given, such as a fraction or a negative number, is kept as
/// `Invalid`, so that the request is refused as invalid input and not as unreadable. Bridges the two forms of the old interface
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum CorticalDimensions {
    Array([u32; 3]),
    Axes { x: u32, y: u32, z: u32 },
    /// Each a [`whole_number`], or else invalid too
    Fractions([f64; 3]),
    Invalid(Unread),
}

impl CorticalDimensions {
    /// None if they were not whole numbers
    pub fn as_arr(&self) -> Option<[u32; 3]> {
        match self {
            Self::Array(dimensions) => Some(*dimensions),
            Self::Axes { x, y, z } => Some([*x, *y, *z]),
            Self::Fractions([x, y, z]) => Some([whole_number(*x)?, whole_number(*y)?, whole_number(*z)?]),
            Self::Invalid(_) => None,
        }
    }
}

/// The part of an editor a parameter of a cortical area belongs to
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum AreaParameterCategory {
    Summary,
    #[serde(rename = "Neural Coding")]
    NeuralCoding,
    #[serde(rename = "Memory Tunables")]
    Memory,
    #[serde(rename = "Neuron Firing Parameters")]
    NeuronFiring,
    #[serde(rename = "Post Synaptic Potential Parameters")]
    PostSynapticPotential,
}

/// What changing a parameter of a cortical area does
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AreaParameterUpdateClass {
    /// Sets how its neurons behave, from the next burst on
    Parameter,
    /// Doesn't change the neurons
    Metadata,
    /// Makes the neurons and synapses of the area anew
    Structural,
}

/// The items of a parameter that is a list
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AreaParameterItem {
    pub key: String,
    pub label: String,
    #[serde(rename = "type")]
    pub item_type: MappingRuleFieldType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
}

/// One key of [`CorticalAreaChanges`], with the values `PUT cortical_area` accepts
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AreaParameter {
    pub key: String,
    /// Other names an edit takes for the key
    pub aliases: Vec<String>,
    pub label: String,
    pub description: String,
    #[serde(rename = "type")]
    pub parameter_type: MappingRuleFieldType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    /// The lowest value. Only given if there is a limit
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    /// The highest value. Only given if there is a limit
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// Where a slider would start. Lower values are accepted too
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_min: Option<f64>,
    /// Where a slider would end. Higher values are accepted too
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggested_max: Option<f64>,
    /// For a list, the one kind of item it has
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fields: Option<Vec<AreaParameterItem>>,
    /// For a choice, the values it can have
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enum_values: Option<Vec<String>>,
    pub category: AreaParameterCategory,
    /// The groups of areas that have it, as the property `cortical_group`
    pub applies_to: Vec<String>,
    /// Whether a change keeps the neurons, their synapses and what those learned
    pub live_updatable: bool,
    pub update_class: AreaParameterUpdateClass,
    /// What the area asked for has now. Only given if one was asked for, and null if that is not known
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_value: Option<AreaParameterValue>,
}

/// The value a parameter of a cortical area has, written as reading the area writes it
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum AreaParameterValue {
    NotKnown,
    Flag(bool),
    Whole(i64),
    Decimal(f64),
    Text(String),
    WholePair([i32; 2]),
    WholeTriple([i64; 3]),
    Triple([f64; 3]),
    Texts(Vec<String>),
}

/// A 2D position as `[x, y]` or `{"x", "y"}`, both of which the old interface took
fn read_position_2d<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<[Option<i32>; 2]>, D::Error> {
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum Form {
        Array([Option<i32>; 2]),
        Axes { x: Option<i32>, y: Option<i32> },
    }
    let form: Option<Form> = serde::Deserialize::deserialize(deserializer)?;
    Ok(form.map(|form| match form {
        Form::Array(position) => position,
        Form::Axes { x, y } => [x, y],
    }))
}

/// A threshold increment as `[x, y, z]`, `{"x", "y", "z"}`, or one number for all axes, all of which the old interface took
fn read_increment<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<[f64; 3]>, D::Error> {
    #[derive(serde::Deserialize)]
    #[serde(untagged)]
    enum Form {
        Array([f64; 3]),
        Axes { x: f64, y: f64, z: f64 },
        Every(f64),
    }
    let form: Option<Form> = serde::Deserialize::deserialize(deserializer)?;
    Ok(form.map(|form| match form {
        Form::Array(increment) => increment,
        Form::Axes { x, y, z } => [x, y, z],
        Form::Every(value) => [value; 3],
    }))
}

/// A key that is there, so that null differs from a missing one
fn given<'de, D: serde::Deserializer<'de>, T: serde::Deserialize<'de>>(deserializer: D) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

/// The old interface's `rate_modulated_leak` block. Each setting is missing (kept), null (its default) or a value
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct RateLeakChange {
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub enabled: Option<Option<bool>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub target_firing_per_burst: Option<Option<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub rate_ema_tau_bursts: Option<Option<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub gain: Option<Option<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub leak_min: Option<Option<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub leak_max: Option<Option<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub update_every_n_bursts: Option<Option<u32>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub target_mode: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub arm_bursts: Option<Option<u32>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub arm_tau_bursts: Option<Option<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub min_target_firing_per_burst: Option<Option<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub silent_neurons: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub update_rule: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub leak_levels: Option<Option<u32>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub counter_timeout_bursts: Option<Option<u32>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub leak_target: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub leak_current_min: Option<Option<f32>>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub leak_current_max: Option<Option<f32>>,
    /// Settings that are not known, among them `arm_epoch`. Refused unless null
    #[serde(flatten)]
    pub others: UnknownKeys,
}

/// What to change of a cortical area. Only what is given changes. `area_parameters` describes every key
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct CorticalAreaChanges {
    #[serde(alias = "name")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cortical_name: Option<String>,
    /// Position [x, y, z] or {"x", "y", "z"}
    #[serde(alias = "coordinate_3d", alias = "coordinates", alias = "position")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coordinates_3d: Option<CorticalPosition3d>,
    /// New [x, y, z] or {"x","y","z"}; not for core, memory or twin areas; feeding a memory area needs `forget_memories`; channels share width.
    /// Must agree with `cortical_dimensions_per_device` if both given. Neurorobotics Studio calls it `dimensions`.
    #[serde(alias = "dimensions")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cortical_dimensions: Option<CorticalDimensions>,
    /// Lets memory areas forget for a new size (those that learned from the area) or `temporal_depth` (it and those learners).
    /// Otherwise refused with `ResizeForgetsMemories` or `TemporalDepthForgetsMemories`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forget_memories: Option<bool>,
    /// Sensor and motor areas only: new dimensions of one channel, which times the number of channels in x are those of the area
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cortical_dimensions_per_device: Option<CorticalDimensions>,
    /// Sensor and motor areas only: new number of channels. Each keeps its dimensions if no others are given
    #[serde(default, deserialize_with = "read_whole_number")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dev_count: Option<u32>,
    /// Only 1 is supported. The Brain Visualizer calls it `cortical_neuron_per_vox_count`
    #[serde(default, deserialize_with = "read_whole_number", alias = "cortical_neuron_per_vox_count", alias = "per_voxel_neuron_cnt", alias = "neuron_density")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neurons_per_voxel: Option<u32>,
    /// Position [x, y] in the circuit builder. Ignored if either is null. The Brain Visualizer calls
    /// it `coordinate_2d` when moving areas there
    #[serde(alias = "coordinate_2d")]
    #[serde(default, deserialize_with = "read_position_2d")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub coordinates_2d: Option<[Option<i32>; 2]>,
    #[serde(alias = "firing_threshold")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neuron_fire_threshold: Option<f64>,
    /// Added to the threshold per voxel along [x, y, z]
    #[serde(default, deserialize_with = "read_increment", alias = "firing_threshold_increment")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neuron_fire_threshold_increment: Option<[f64; 3]>,
    /// The old interface's keys for one axis of the increment
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firing_threshold_increment_x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firing_threshold_increment_y: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firing_threshold_increment_z: Option<f64>,
    /// 0 for no limit
    #[serde(alias = "firing_threshold_limit")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neuron_firing_threshold_limit: Option<f64>,
    /// In bursts
    #[serde(default, deserialize_with = "read_whole_number", alias = "refractory_period", alias = "refrac")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neuron_refractory_period: Option<u32>,
    /// 0 to 1
    #[serde(alias = "leak_coefficient", alias = "leak")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neuron_leak_coefficient: Option<f64>,
    /// 0 to 1
    #[serde(alias = "leak_variability")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neuron_leak_variability: Option<f64>,
    /// 0 for no limit
    #[serde(default, deserialize_with = "read_whole_number", alias = "consecutive_fire_cnt_max", alias = "consecutive_fire_count")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neuron_consecutive_fire_count: Option<u32>,
    /// In bursts
    #[serde(default, deserialize_with = "read_whole_number", alias = "snooze_length", alias = "snooze_period")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neuron_snooze_period: Option<u32>,
    #[serde(alias = "mp_charge_accumulation")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neuron_mp_charge_accumulation: Option<bool>,
    /// 0 to 1
    #[serde(alias = "excitability")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neuron_excitability: Option<f64>,
    #[serde(alias = "postsynaptic_current")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neuron_post_synaptic_potential: Option<f64>,
    #[serde(alias = "postsynaptic_current_max")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neuron_post_synaptic_potential_max: Option<f64>,
    #[serde(alias = "degeneration")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neuron_degeneracy_coefficient: Option<f64>,
    #[serde(alias = "psp_uniform_distribution")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neuron_psp_uniform_distribution: Option<bool>,
    #[serde(alias = "mp_driven_psp")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neuron_mp_driven_psp: Option<bool>,
    /// Memory areas only: the lifespan of a new memory, in bursts. At least 1
    #[serde(default, deserialize_with = "read_whole_number", alias = "init_lifespan")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neuron_init_lifespan: Option<u32>,
    /// Memory areas only: what the lifespan of a new memory grows by each time its pattern is seen again
    #[serde(default, deserialize_with = "read_whole_number", alias = "lifespan_growth_rate")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neuron_lifespan_growth_rate: Option<u32>,
    /// Memory areas only: the lifespan at which a memory becomes long-term. At least 1
    #[serde(default, deserialize_with = "read_whole_number", alias = "longterm_mem_threshold")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub neuron_longterm_mem_threshold: Option<u32>,
    /// Memory areas only: how many bursts a pattern lasts, 1 to 65535. Another one needs `forget_memories` if the area holds memories
    #[serde(default, deserialize_with = "read_whole_number")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temporal_depth: Option<u32>,
    /// Memory areas only: the most memories, 0 for as many as it has room for
    #[serde(default, deserialize_with = "read_whole_number")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_neuron_cap: Option<u32>,
    /// Memory areas only: "lru" or "none"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ltm_eviction: Option<LongTermEviction>,
    /// Charge lost per burst by every neuron, besides the leak share. 0 or more
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub neuron_constant_leak: Option<f64>,
    /// The self regulating leak, as the old interface wrote it. Only the given settings change, a null setting goes back to its default,
    /// and null instead of the whole block takes it away
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "given")]
    pub rate_modulated_leak: Option<Option<RateLeakChange>>,
    /// Sensor areas only: whether the last frame stays while no new one arrives
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensory_hold_last_frame: Option<bool>,
    /// Sensor and motor areas only: the group of the unit, also written as a whole float or as text. The ID of the area stays. Areas of
    /// one call move at once, so two can swap
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_id: Option<WrittenNumber>,
    /// Names of the modulators that act on the area, in the order their effects are combined. Empty for none
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modulators: Option<Vec<String>>,
    /// Whether visualizers draw the area
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    /// Free text kept with the area. Empty for none
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cortical_sub_group: Option<String>,
}

impl CorticalAreaChanges {
    /// Only what is asked for is written, so this is a set of changes without a key
    pub(crate) fn asks_nothing(&self) -> bool {
        serde_json::to_string(self).is_ok_and(|text| text == "{}")
    }
}

/// What reading a cortical area gives and an edit can't change. The Brain Visualizer sends an area back, so an edit takes these if they are
/// as the area has them. Counts and indexes are decimals, as it may write 3 as 3.0
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ReadOnlyKeys {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) cortical_id: Option<SentBack<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) cortical_id_s: Option<SentBack<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) cortical_idx: Option<SentBack<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) area_type: Option<SentBack<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) cortical_group: Option<SentBack<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) cortical_type: Option<SentBack<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) neuron_count: Option<SentBack<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) synapse_count: Option<SentBack<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) incoming_synapse_count: Option<SentBack<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) outgoing_synapse_count: Option<SentBack<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) neuron_plasticity_constant: Option<SentBack<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) neuron_burst_engine_active: Option<SentBack<bool>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) mp_learning_enabled: Option<SentBack<bool>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) mp_change_mode: Option<SentBack<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) properties: Option<SentBack<SentExtraProperties>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) cortical_subtype: Option<SentBack<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) encoding_type: Option<SentBack<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) encoding_format: Option<SentBack<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) unit_id: Option<SentBack<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) subunit_id: Option<SentBack<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) coding_signage: Option<SentBack<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) coding_behavior: Option<SentBack<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) coding_type: Option<SentBack<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) coding_options: Option<SentBack<CorticalIOCodingOptions>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) parent_region_id: Option<SentBack<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) visualization_voxel_granularity: Option<SentBack<[f64; 3]>>,
    /// Which agent asks changes nothing: an area in use doesn't move, whoever asks
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) requester_agent_id: Option<Unread>,
}

impl ReadOnlyKeys {
    /// Whether none of these has to be compared with the area
    pub(crate) fn asks_nothing(&self) -> bool {
        *self
            == Self {
                requester_agent_id: self.requester_agent_id,
                ..Self::default()
            }
    }
}

/// An edit of a cortical area, as the flat body the Brain Visualizer sends
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct CorticalAreaEdit {
    pub cortical_id: CorticalIdentifierBase64,
    #[serde(flatten)]
    pub changes: CorticalAreaChanges,
    #[serde(flatten)]
    pub read_only: ReadOnlyKeys,
    /// Every other key. They are refused unless null. Must be the last field, as it takes whatever keys are left
    #[serde(flatten)]
    pub unknown: UnknownKeys,
}

/// The changes to only one area of a [`MultiCorticalAreaEdit`]
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct OwnCorticalAreaChanges {
    #[serde(flatten)]
    pub changes: CorticalAreaChanges,
    /// As in [`CorticalAreaEdit`]
    #[serde(flatten)]
    pub read_only: ReadOnlyKeys,
    /// As in [`CorticalAreaEdit`]
    #[serde(flatten)]
    pub unknown: UnknownKeys,
}

/// The outcome of a `CorticalAreaEdit`
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct CorticalAreaEdited {
    pub message: String,
    /// ID after the update
    pub cortical_id: CorticalIdentifierBase64,
    /// ID before the update
    pub previous_cortical_id: String,
    /// The memory areas that forgot their memories for the new size or temporal depth. Left out if none did
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forgotten_memories: Vec<ForgottenMemories>,
    /// The old interface's count of those memories, as text. Left out if none were forgotten
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_neurons_removed: Option<String>,
    /// Why, for the old interface. Left out with the count
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_neurons_removed_reason: Option<String>,
    /// The twins that got the new size of their source. Left out if none did
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resized_twins: Vec<CorticalIdentifierBase64>,
}

/// A memory area that forgot, or would forget, everything it holds
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ForgottenMemories {
    pub cortical_id: CorticalIdentifierBase64,
    /// How many memories it held, or holds now
    pub memories: u32,
}

/// An edit of several cortical areas, as the flat body the Brain Visualizer sends
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct MultiCorticalAreaEdit {
    pub cortical_id_list: Vec<CorticalIdentifierBase64>,
    /// Applied to every listed area
    #[serde(flatten)]
    pub shared_changes: CorticalAreaChanges,
    /// As in [`CorticalAreaEdit`], for every listed area
    #[serde(flatten)]
    pub read_only: ReadOnlyKeys,
    /// The ID of a listed area holds its [`OwnCorticalAreaChanges`], which override the shared ones. Other keys are refused unless null.
    /// Must be the last field, as it takes whatever keys are left
    #[serde(flatten)]
    pub per_area_changes: HashMap<String, serde_json::Value>,
}

/// The outcome of a `MultiCorticalAreaEdit`
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct MultiCorticalAreaEdited {
    pub message: String,
    /// Comma-separated IDs of the updated areas
    pub cortical_ids: String,
    /// As in [`CorticalAreaEdited`], of every edit. An area that forgot for more than one of them is there once, with all it forgot
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forgotten_memories: Vec<ForgottenMemories>,
    /// As in [`CorticalAreaEdited`], of every edit
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resized_twins: Vec<CorticalIdentifierBase64>,
}

/// An area of a sensor or motor unit, and the group it goes to
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct GroupMove {
    pub cortical_id: CorticalIdentifierBase64,
    pub group_id: u16,
}

/// An area that went to another group. The old core made a new ID from the group. Here the ID stays, so both are the same
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MovedGroupArea {
    pub old_id: CorticalIdentifierBase64,
    pub new_id: CorticalIdentifierBase64,
}

/// One cortical area, as the body `{"cortical_id": ...}`
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct CorticalAreaIdOnly {
    pub cortical_id: CorticalIdentifierBase64,
}

/// A selection of cortical areas
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct CorticalAreaIdList {
    pub cortical_id_list: Vec<CorticalIdentifierBase64>,
}

/// Why a cortical area could not be created. Written by hand, as it holds numbers the generated ones can't
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, thiserror::Error)]
pub enum CreateCustomCorticalAreaFeagiRequestMessageError {
    #[error("This function is not implemented!")]
    NotImplemented,
    #[error("A required field is missing or malformed, a dimension is zero, or there are too many neurons")]
    InvalidInput,
    #[error("The brain region does not exist")]
    RegionNotFound,
    #[error("Custom cortical areas can't be placed in the root brain region")]
    RegionNotAllowed,
    #[error("The brain would need {needs_mb} MB, and the most is {limit_mb} MB")]
    BrainTooLarge { needs_mb: u64, limit_mb: u64 },
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    #[error("The cortical area could not be added to the connectome")]
    CreationFailed,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for CreateCustomCorticalAreaFeagiRequestMessageError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

/// Why a cortical area could not be cloned. Written by hand, as it holds numbers the generated ones can't
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, thiserror::Error)]
pub enum CreateCloneFeagiRequestMessageError {
    #[error("This function is not implemented!")]
    NotImplemented,
    #[error("No cortical area has the source ID")]
    CorticalAreaNotFound,
    #[error("Only custom and memory cortical areas can be cloned")]
    NotCustomArea,
    #[error("parent_region_id is not the region of the source area, where the clone goes")]
    RegionMismatch,
    #[error("A memory area's twin can't be cloned with its mappings. Clone it without them")]
    MemoryInputNotCloneable,
    #[error("The brain would need {needs_mb} MB, and the most is {limit_mb} MB")]
    BrainTooLarge { needs_mb: u64, limit_mb: u64 },
    #[error("The connectome refused the mappings of the clone, so it was not made")]
    MappingsRefused,
    /// The words of the board rule, which name the connections. The clone was not made
    #[error("{0}")]
    BoardRule(ErrorWords),
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    #[error("The cortical area could not be added to the connectome")]
    CreationFailed,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for CreateCloneFeagiRequestMessageError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

/// The names of keys of a request. A fixed size, so that the error holding it has one
pub type FieldNames = heapless::String<96>;

/// The most memory areas [`EditCorticalAreaFeagiRequestMessageError::ResizeForgetsMemories`] and
/// [`EditCorticalAreaFeagiRequestMessageError::TemporalDepthForgetsMemories`] list
pub const MOST_MEMORY_AREAS_LISTED: usize = 16;

/// A memory area that would forget if an area is resized, or if a memory area gets another temporal depth
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MemoryAreaToForget {
    pub cortical_id: CorticalIdentifierBase64,
    /// How many memories it holds now
    pub memories: u32,
    /// The twin of the area that plays them back, which would get the new size too. Null if it has none, and for a temporal depth
    pub twin: Option<CorticalIdentifierBase64>,
    /// True if it learned from the area itself, or is the area that gets another temporal depth. False if it did only through another memory area: from one that forgets, or from what one
    /// plays back. Those that learned from the area come first
    pub learned_directly: bool,
}

/// Why a cortical area could not be changed. Written by hand, as it holds numbers the generated ones can't
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, thiserror::Error)]
pub enum EditCorticalAreaFeagiRequestMessageError {
    #[error("This function is not implemented!")]
    NotImplemented,
    #[error("The cortical area does not exist")]
    CorticalAreaNotFound,
    #[error("A value can't be represented by the neuron model, or the dimensions are not whole numbers above zero or give too many neurons")]
    InvalidInput,
    #[error("These can't be changed by editing an area, or are not known: {0}")]
    FieldsNotSupported(FieldNames),
    #[error("The dimensions of the area are not those of a channel times the number of channels")]
    SizesDisagree,
    #[error("Neural parameters can only be changed on Feagi Legacy and memory areas for now")]
    UnsupportedNeuronModel,
    #[error("With another temporal depth memory areas would forget all their memories: {} listed, {not_listed} more. Ask again with forget_memories to go on", memory_areas.len())]
    TemporalDepthForgetsMemories {
        /// The area itself first, then those that learned from it
        memory_areas: heapless::Vec<MemoryAreaToForget, MOST_MEMORY_AREAS_LISTED>,
        /// How many more there are than the list has room for
        not_listed: u32,
    },
    #[error("The memory area has room for {most} memories. It can't get more room while the brain runs")]
    NoRoomForMemoryCap { most: u32 },
    #[error("The connectome could not apply the change")]
    ConnectomeEditFailed,
    #[error("Core areas can't be resized")]
    CoreAreaNotResizable,
    #[error("Memory areas have no size, and a twin gets the size of its source")]
    ResizeAreaFeedsMemory,
    #[error("Memory areas would forget all their memories: {} listed, {not_listed} more. Ask again with forget_memories to go on", memory_areas.len())]
    ResizeForgetsMemories {
        /// A fixed size, so that the error holding it has one
        memory_areas: heapless::Vec<MemoryAreaToForget, MOST_MEMORY_AREAS_LISTED>,
        /// How many more there are than the list has room for
        not_listed: u32,
    },
    #[error("Too many areas would be resized together, or too many memory areas would forget. The most is {most} of each")]
    ResizeTooManyAreas { most: u32 },
    #[error("The area is a sensor or motor area, but it is not known of which unit")]
    UnitAreaNotResizable,
    #[error("dev_count and cortical_dimensions_per_device are only for areas of sensor and motor units")]
    AreaHasNoChannels,
    #[error("dev_count has to be 1 to 65535")]
    InvalidDeviceCount,
    #[error("The number of channels of the area is not known. Give dev_count and cortical_dimensions_per_device")]
    ChannelsUnknown,
    #[error("A width of {width} can't be shared evenly by {channels} channels")]
    ChannelsDontDivideWidth { width: u32, channels: u16 },
    #[error("The unit of the area can't have this size: {0}")]
    UnitRefused(RequestError),
    #[error("Something connected to the brain uses the area")]
    AreaUsedByAgent,
    #[error("Only one neuron per voxel is supported")]
    DensityNotSupported,
    #[error("The new size needs more synapses than can be indexed")]
    TooManySynapses,
    #[error("The brain would need {needs_mb} MB, and the most is {limit_mb} MB")]
    BrainTooLarge { needs_mb: u64, limit_mb: u64 },
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    #[error("Outside the limits that parameter_schema gives: {0}")]
    OutOfRange(FieldNames),
    #[error("The area was made by a modulator to start it, so it stays one neuron, and its duration and pause are set on the modulator")]
    AreaBelongsToModulator,
    #[error("The genome has no modulator of one of the names")]
    UnknownModulator,
    #[error("A modulator is named twice, or does not act on this kind of area")]
    InvalidModulators,
    #[error("Only areas of sensor and motor units have a group")]
    NotOfAUnit,
    #[error("An area is listed more than once")]
    ListedTwice,
    #[error("Another area of the same kind has one of the groups")]
    GroupTaken,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for EditCorticalAreaFeagiRequestMessageError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

/// Why the areas of a unit could not be created. Written by hand, as it holds what the generated ones can't
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, thiserror::Error)]
pub enum CreateCorticalAreaFeagiRequestMessageError {
    #[error("This function is not implemented!")]
    NotImplemented,
    #[error("cortical_type must be IPU or OPU")]
    InvalidCorticalType,
    #[error("cortical_id is not the key of a unit of this cortical_type. ipu/types and opu/types list them")]
    UnknownUnit,
    #[error("device_count has to be 1 to 65535")]
    InvalidDeviceCount,
    #[error("Only one neuron per voxel is supported")]
    DensityNotSupported,
    #[error("The unit has no subunit {subunit}")]
    NoSuchSubunit { subunit: u8 },
    #[error("data_type_configs_by_subunit missing entry for subunit {subunit}")]
    MissingDataTypeConfig { subunit: u8 },
    #[error("data_type_configs_by_subunit: subunit {subunit} can't have the config {config}")]
    DataTypeConfigNotSupported { subunit: u8, config: u16 },
    #[error("data_type_configs_by_subunit: the subunits of a unit all have the same frame change handling and positioning")]
    DataTypeConfigsDontMatch,
    #[error("The unit can't be made like this: {0}")]
    UnitRefused(RequestError),
    #[error("Subunit {subunit} would have more neurons than can be indexed")]
    SubunitTooLarge { subunit: u8 },
    /// If memory areas would forget for several areas of the unit, the ID is of the first, and the reason lists the memory areas for all
    #[error("Area {cortical_id} of the unit, the first that is refused, exists already and could not be resized: {reason}")]
    ResizeRefused { cortical_id: CorticalIdentifierBase64, reason: EditCorticalAreaFeagiRequestMessageError },
    #[error("The brain would need {needs_mb} MB, and the most is {limit_mb} MB")]
    BrainTooLarge { needs_mb: u64, limit_mb: u64 },
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    #[error("An area of the unit could not be added to the connectome")]
    CreationFailed,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for CreateCorticalAreaFeagiRequestMessageError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

/// Something that lists a modulator. Exactly one of the two forms
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum ModulatorUserInfo {
    Area { cortical_area: CorticalIdentifierBase64 },
    Connection { src_cortical_area: CorticalIdentifierBase64, dst_cortical_area: CorticalIdentifierBase64 },
}

/// Modulators that watched a deleted area. They stay, but nothing starts them until they get another area to watch. So a connection with a gate
/// among them stays closed
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ModulatorsWithoutDriver {
    pub modulators: u32,
    /// The name of the first of them
    pub first_modulator: String,
    /// The areas and connections that list any of them
    pub users: u32,
    pub first_user: Option<ModulatorUserInfo>,
}

/// Errors of deleting a cortical area. Written by hand, as generated errors have no kind of their own
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum DeleteCorticalAreaFeagiRequestMessageError {
    #[error("No cortical area has that ID")]
    CorticalAreaNotFound,
    #[error("Core areas can't be deleted")]
    CoreAreaNotDeletable,
    #[error("The area plays back a memory area, and goes with it")]
    TwinBelongsToMemory,
    #[error("The area was made by a modulator to start it, and goes with that")]
    AreaBelongsToModulator,
    #[error("Something connected to the brain uses the area")]
    AreaUsedByAgent,
    #[error("The connectome refuses to remove the area")]
    EngineRefusedRemoval,
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    #[error("The connectome could not remove the area")]
    ConnectomeEditFailed,
    #[error("This function is not implemented!")]
    NotImplemented,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for DeleteCorticalAreaFeagiRequestMessageError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

/// Errors of deleting cortical areas. Written by hand, as generated errors have no kind of their own
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum DeleteMultiCorticalAreaFeagiRequestMessageError {
    #[error("The list is empty")]
    InvalidInput,
    #[error("No cortical area has one of the IDs")]
    CorticalAreaNotFound,
    #[error("Core areas can't be deleted")]
    CoreAreaNotDeletable,
    #[error("An area plays back a memory area that is not in the list, and goes with it")]
    TwinBelongsToMemory,
    #[error("One of the areas was made by a modulator to start it, and goes with that")]
    AreaBelongsToModulator,
    #[error("Something connected to the brain uses one of the areas")]
    AreaUsedByAgent,
    #[error("The connectome refuses to remove one of the areas")]
    EngineRefusedRemoval,
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    #[error("The connectome could not remove an area")]
    ConnectomeEditFailed,
    #[error("This function is not implemented!")]
    NotImplemented,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for DeleteMultiCorticalAreaFeagiRequestMessageError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

/// Errors of moving areas to other groups. Written by hand, as generated errors have no kind of their own
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum CreateMoveGroupsFeagiRequestMessageError {
    #[error("The list is empty")]
    InvalidInput,
    #[error("No cortical area has one of the IDs")]
    CorticalAreaNotFound,
    #[error("One of the areas is not of a sensor or motor unit")]
    NotOfAUnit,
    #[error("One of the areas is listed more than once")]
    ListedTwice,
    #[error("Another area of the same kind has one of the groups")]
    GroupTaken,
    #[error("Something connected to the brain uses one of the areas")]
    AreaUsedByAgent,
    #[error("This function is not implemented!")]
    NotImplemented,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for CreateMoveGroupsFeagiRequestMessageError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

/// Errors of resetting the weights of areas. Written by hand, as generated errors have no kind of their own
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum EditResetWeightsFeagiRequestMessageError {
    #[error("No cortical area has one of the IDs. Nothing was reset")]
    CorticalAreaNotFound,
    #[error("area_list is empty")]
    EmptyAreaList,
    #[error("The connectome did not take the change")]
    ConnectomeEditFailed,
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    #[error("This function is not implemented!")]
    NotImplemented,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for EditResetWeightsFeagiRequestMessageError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;
}

define_request_message_category! {
    category_name: "CorticalArea",
    base_path: "v1/cortical_area",
    category_description: "Cortical area management: listing, properties, creation, cloning, updates, runtime resets and deletion, plus IPU/OPU type metadata and voxel/memory introspection",
    read: {
        "Visualization": {
            path: "visualization",
            description: "Always enabled, as in the old interface",
            alloc_only: true,
            response: {
                enabled: bool,
            },
        },
        "MappingRestrictions": {
            path: "mapping_restrictions",
            description: "Always empty, as in the old interface",
            alloc_only: true,
            flatten: true,
            response: {
                restrictions: HashMap<String, Vec<String>>,
            },
        },
        "Ipu": {
            path: "ipu",
            description: "List the IDs of all IPU (sensory) cortical areas",
            alloc_only: true,
            response: {
                cortical_ids: Vec<CorticalIdentifierBase64>, "IDs of all IPU cortical areas",
            },
        },
        "Opu": {
            path: "opu",
            description: "List the IDs of all OPU (motor) cortical areas",
            alloc_only: true,
            response: {
                cortical_ids: Vec<CorticalIdentifierBase64>, "IDs of all OPU cortical areas",
            },
        },
        "IpuTypes": {
            path: "ipu/types",
            description: "Get metadata (encodings, formats, units, topology) for every available IPU type",
            alloc_only: true,
            flatten: true,
            response: {
                types: HashMap<String, CorticalTypeMetadata>, "Metadata keyed by IPU type key (e.g. 'isvi')",
            },
        },
        "OpuTypes": {
            path: "opu/types",
            description: "Get metadata (encodings, formats, units, topology) for every available OPU type",
            alloc_only: true,
            flatten: true,
            response: {
                types: HashMap<String, CorticalTypeMetadata>, "Metadata keyed by OPU type key (e.g. 'omot')",
            },
        },
        "CorticalAreaIdList": {
            path: "cortical_area_id_list",
            description: "List the IDs of every cortical area in the genome (IPU, OPU, custom, memory and core)",
            alloc_only: true,
            response: {
                cortical_ids: Vec<CorticalIdentifierBase64>, "All cortical area IDs",
            },
        },
        "CorticalAreaNameList": {
            path: "cortical_area_name_list",
            description: "List the human-readable names of every cortical area",
            alloc_only: true,
            response: {
                cortical_area_name_list: Vec<String>, "All cortical area names",
            },
        },
        "CorticalIdNameMapping": {
            path: "cortical_id_name_mapping",
            description: "Get a map of cortical area IDs to their names",
            alloc_only: true,
            response: {
                mapping: HashMap<CorticalIdentifierBase64, String>, "Cortical area ID to name",
            },
        },
        "CorticalTypes": { // Skip
            path: "cortical_types",
            description: "Get the available cortical area types (sensory, motor, memory, custom)",
            alloc_only: true,
            response: {
                cortical_types: Vec<String>, "Available cortical area types",
            },
        },
        "CorticalMapDetailed": {
            path: "cortical_map_detailed",
            description: "Get detailed source-to-destination connectivity mappings with mapping rules, for every area that has outgoing mappings",
            alloc_only: true,
            flatten: true,
            response: {
                mappings: HashMap<CorticalIdentifierBase64, HashMap<CorticalIdentifierBase64, Vec<MappingRule>>>, "Source area ID to its cortical_mapping_dst object (destination ID to list of mapping rules)",
            },
        },
        "CorticalLocations2d": {
            path: "cortical_locations_2d",
            description: "Get the 2D visualization position of every cortical area",
            alloc_only: true,
            response: {
                locations: HashMap<CorticalIdentifierBase64, (i32, i32)>, "Cortical area ID to (x, y)",
            },
        },
        "CorticalAreaGeometry": {
            path: "cortical_area/geometry",
            description: "Get full geometry, neural parameters and metadata for every cortical area (used by the Brain Visualizer when loading a genome)",
            alloc_only: true,
            flatten: true,
            response: {
                areas: HashMap<CorticalIdentifierBase64, CorticalAreaGeometry>, "Cortical area ID to its geometry",
            },
        },
        "CorticalVisibility": {
            path: "cortical_visibility",
            description: "Get the visibility flag of every cortical area",
            alloc_only: true,
            response: {
                visibility: HashMap<CorticalIdentifierBase64, bool>, "Cortical area ID to visibility flag",
            },
        },
        "VisualizationContext": {
            path: "visualization_context",
            description: "Get where each cortical area is in the streamed neuron visualization. Must be read again once the change counter of the stream differs",
            alloc_only: true,
            response: {
                change_counter: u16, "Change counter of the visualization this is for",
                read_start_byte_indexes: HashMap<CorticalIdentifierBase64, u64>, "Cortical area ID to the index of the byte its neurons start at",
            },
        },
        "ParameterSchema": {
            path: "parameter_schema",
            description: "Get the parameters an edit of a cortical area accepts, and the values of each",
            alloc_only: true,
            payload: {
                cortical_id: Option<CorticalIdentifierBase64>, "Only the parameters this area has, with their current values. Those of every area if not given",
            },
            response: {
                cortical_id: Option<CorticalIdentifierBase64>, "The area asked for, if any",
                area_group: Option<String>, "Its group: IPU, OPU, CORE, CUSTOM or MEMORY",
                categories: Vec<AreaParameterCategory>, "The parts of an editor, in order",
                parameters: Vec<AreaParameter>,
            },
            error: {
                CorticalAreaNotFound: "The cortical area does not exist",
            },
        },
        "VoxelNeurons": { // cannot be implemented, skip
            path: "voxel_neurons",
            description: "List every neuron at a voxel of a cortical area, with live properties and paginated synapse details (at most 50 outgoing and 50 incoming per page)",
            alloc_only: true,
            payload: {
                cortical_id: CorticalIdentifierBase64, "Base64 cortical area ID",
                x: u32, "Voxel X within the area",
                y: u32, "Voxel Y within the area",
                z: u32, "Voxel Z within the area",
                synapse_page: Option<u32>, "0-based synapse detail page (default 0)",
            },
            response: {
                cortical_id: CorticalIdentifierBase64, "Base64 cortical area ID",
                cortical_name: String, "Name of the cortical area",
                cortical_idx: u32, "Internal index of the cortical area",
                voxel_coordinate: [u32; 3], "The queried voxel",
                x: u32,
                y: u32,
                z: u32,
                synapse_page: u32, "Echo of the requested synapse page",
                neuron_count: u64, "Number of neurons at the voxel",
                neurons: Vec<serde_json::Value>, "Per-neuron property snapshots with outgoing_synapses / incoming_synapses",
            },
            error: {
                CorticalAreaNotFound: "No cortical area has that ID",
                IntrospectionUnavailable: "The engine cannot inspect neurons per voxel",
            },
        },
        "Memory": {
            path: "memory",
            description: "Get runtime stats, genome memory parameters, upstream wiring, synapse counts and the memories, in pages, of a memory cortical area",
            alloc_only: true,
            payload: {
                cortical_id: CorticalIdentifierBase64, "Base64 ID of a memory cortical area",
                page: Option<u32>, "0-based page of memories (default 0)",
                page_size: Option<u32>, "Memories on a page (default 20, max 32)",
            },
            response: {
                cortical_id: CorticalIdentifierBase64,
                cortical_idx: u32,
                cortical_name: String,
                short_term_neuron_count: u64,
                long_term_neuron_count: u64,
                memory_parameters: MemoryCorticalAreaParameters, "Genome memory parameters",
                upstream_cortical_area_indices: Vec<u32>, "Indices of areas feeding pattern detection",
                upstream_cortical_area_count: u64,
                upstream_pattern_cache_size: u64, "Distinct temporal patterns cached for this area",
                incoming_synapse_count: u64,
                outgoing_synapse_count: u64,
                total_memory_neuron_ids: u64, "Memories the area holds, on all pages",
                page: u32,
                page_size: u32,
                memory_neuron_ids: Vec<u64>, "Always empty, for programs of the old core: a memory is named by its area and its number",
                memories: Vec<MemoryItem>, "This page of memories, the one recalled or formed most recently first",
                has_more: bool, "True when further pages exist",
            },
            error: {
                CorticalAreaNotFound: "No cortical area has that ID",
                NotAMemoryArea: "The cortical area is not a memory area",
                InvalidCorticalId: "The cortical ID is not valid base64",
                IntrospectionUnavailable: "The engine cannot provide memory runtime detail",
            },
        },
        "AreaMemoryUsage": {
            path: ":cortical_id<String>/memory_usage",
            path_item_descriptions: {
                cortical_id: "Cortical area ID",
            },
            description: "Roughly how much memory the neurons of a cortical area take",
            alloc_only: true,
            response: {
                memory_bytes: u64,
            },
            error: {
                CorticalAreaNotFound: "The cortical area does not exist",
            },
        },
    },
    create: {
        "MappingRestrictions": {
            path: "mapping_restrictions",
            description: "Always empty, as in the old interface",
            alloc_only: true,
            flatten: true,
            response: {
                restrictions: HashMap<String, Vec<String>>,
            },
        },
        "MappingRestrictionsBetweenAreas": {
            path: "mapping_restrictions_between_areas",
            description: "Always empty, as in the old interface",
            alloc_only: true,
            flatten: true,
            response: {
                restrictions: HashMap<String, Vec<String>>,
            },
        },
        "CorticalNameLocation": {
            path: "cortical_name_location",
            description: "Get the 2D location of a cortical area by name",
            alloc_only: true,
            payload: {
                cortical_name: String, "Name of the cortical area",
            },
            response: {
                locations: HashMap<CorticalIdentifierBase64, (i32, i32)>, "Single entry: cortical area ID to (x, y)",
            },
        },
        "CorticalAreaProperties": {
            path: "cortical_area_properties",
            description: "Get the full properties of a single cortical area",
            alloc_only: true,
            flatten: true,
            payload: {
                area: CorticalAreaIdOnly, "`cortical_id`, the base64 cortical area ID",
            },
            response: {
                info: CorticalAreaInfo, "Full properties of the area, each at the top level",
            },
            error: {
                CorticalAreaNotFound: "The cortical area does not exist",
            },
        },
        "MultiCorticalAreaProperties": {
            path: "multi/cortical_area_properties",
            description: "Get the full properties of several cortical areas (unknown IDs are skipped)",
            alloc_only: true,
            flatten: true,
            payload: {
                selection: CorticalAreaIdList, "`cortical_id_list`, the base64 cortical area IDs",
            },
            response: {
                areas: HashMap<CorticalIdentifierBase64, CorticalAreaInfo>, "Cortical area ID to its properties",
            },
        },
        "CorticalArea": {
            path: "cortical_area",
            description: "Create the cortical areas of an IPU (sensory) or OPU (motor) cortical unit in the root brain region, one per sub-unit, with the unit's default topology. An area of the same group and data type that exists already keeps its name, place and settings. If it has another size or device count than asked for, it is resized as by editing it (refused if memory areas would forget, unless forget_memories is given), and the missing areas of the unit are created. Asking twice changes nothing the second time. If an area fails after others were resized, the reply is that error alone: those stay resized, what was forgotten for them stays forgotten, and neither is listed",
            alloc_only: true,
            payload: {
                change_agent_id: Option<ChangeAuthorId>, "Who asks. Over REST the X-FEAGI-Agent-Id header",
                cortical_id: String, "IPU/OPU type key, e.g. 'isvi' or 'omot'",
                cortical_type: String, "'IPU' or 'OPU'",
                device_count: WrittenNumber, "Number of devices; scales X of each sub-unit. A number or text",
                coordinates_3d: [i32; 3], "Base 3D position of the unit",
                coordinates_2d: Option<[Option<i32>; 2]>, "Position [x, y] in the circuit builder. Nulls (which the Brain Visualizer sends if undefined) are as if not given, placing it at [0, 0]",
                cortical_name: Option<String>, "Name of every area created. The default names if not given or empty",
                data_type_configs_by_subunit: HashMap<u8, WrittenNumber>, "Data type config per sub-unit index, as `config_value` in genome/cortical_template, a number or text. One may be left out if those of the others say what it is",
                group_id: Option<u16>, "Unit/group index, default 0",
                unit_id: Option<u16>, "Overrides group_id when set",
                neurons_per_voxel: Option<u32>, "Only 1 is supported, the default",
                per_device_dimensions: Option<[u32; 3]>, "Per-device dimensions [x, y, z] of every sub-unit",
                per_device_dimensions_by_subunit: Option<HashMap<u8, [u32; 3]>>, "Per-device dimensions [x, y, z] per sub-unit index, over `per_device_dimensions`",
                forget_memories: Option<bool>, "Whether memory areas may forget all their memories for the areas that are resized, as in an edit",
                psp_uniform_distribution: Option<bool>, "Whether each neuron of the new areas gives all its targets the same potential, instead of sharing it between them. The default of the kind of area if not given",
                neuron_psp_uniform_distribution: Option<bool>, "The same as `psp_uniform_distribution`, which goes first if both are given",
            },
            response: {
                message: String,
                cortical_id: String, "ID of the first area of the unit (backward compatibility)",
                cortical_ids: String, "IDs of all areas of the unit in the order of its sub-units, also of those that existed already, separated by a comma and a space",
                unit_count: u32, "Number of areas in `cortical_ids`",
                areas: Vec<CorticalAreaInfo>, "Full details of every created area. Empty if the unit existed already",
                forgotten_memories: Option<Vec<ForgottenMemories>>, "The memory areas that forgot for the resized areas, as in an edit. Left out over REST if none did",
                resized_twins: Option<Vec<CorticalIdentifierBase64>>, "The twins that got the new size of their source. Left out over REST if none did",
            },
            error: CreateCorticalAreaFeagiRequestMessageError,
        },
        "CustomCorticalArea": {
            path: "custom_cortical_area",
            description: "Create a custom cortical area, or a memory area (sub_group_id MEMORY), inside a brain region. A memory area gets the default settings, which an edit can change",
            alloc_only: true,
            payload: {
                change_agent_id: Option<ChangeAuthorId>, "Who asks. Over REST the X-FEAGI-Agent-Id header",
                cortical_name: String, "Name of the new area",
                cortical_dimensions: [u32; 3], "Dimensions [x, y, z]",
                coordinates_3d: [i32; 3], "Position [x, y, z]",
                coordinates_2d: Option<[Option<i32>; 2]>, "Position [x, y] in the circuit builder. Nulls (which the Brain Visualizer sends if undefined) are as if not given, placing it at [0, 0]",
                brain_region_id: String, "Brain region the area belongs to (required)",
                cortical_sub_group: Option<String>, "Optional sub group name",
                sub_group_id: Option<String>, "'MEMORY', in any case of letters, for a memory area, which has no size, so any dimensions are taken and ignored",
                cortical_group: Option<String>, "Sent by the Brain Visualizer (e.g. 'CUSTOM'), unused",
                psp_uniform_distribution: Option<bool>, "Whether each neuron of the new areas gives all its targets the same potential, instead of sharing it between them. The default of the kind of area if not given",
                neuron_psp_uniform_distribution: Option<bool>, "The same as `psp_uniform_distribution`, which goes first if both are given",
            },
            response: {
                message: String,
                cortical_id: CorticalIdentifierBase64, "Generated base64 ID of the new area",
                cortical_name: String,
            },
            error: CreateCustomCorticalAreaFeagiRequestMessageError,
        },
        "Clone": {
            path: "clone",
            description: "Clone a custom cortical area, optionally with its incoming and outgoing mappings. What those learned is not cloned. Memory areas are refused for now",
            alloc_only: true,
            payload: {
                change_agent_id: Option<ChangeAuthorId>, "Who asks. Over REST the X-FEAGI-Agent-Id header",
                source_area_id: CorticalIdentifierBase64, "Base64 ID of the area to clone",
                new_name: String, "Name of the clone",
                coordinates_3d: [i32; 3], "3D position of the clone",
                coordinates_2d: [i32; 2], "2D visualization position of the clone",
                parent_region_id: Option<String>, "The clone goes into the region of the source area. If set, it must be that one",
                clone_cortical_mapping: bool, "Also clone incoming and outgoing mappings",
            },
            response: {
                message: String,
                new_area_id: String, "Base64 ID of the clone",
            },
            error: CreateCloneFeagiRequestMessageError,
        },
        "MoveGroups": {
            path: "move_groups",
            description: "Move areas of sensor and motor units to other groups, all or none. All move at once, so two areas can swap. IDs, neurons and mappings stay",
            alloc_only: true,
            payload: {
                change_agent_id: Option<ChangeAuthorId>, "Who asks. Over REST the X-FEAGI-Agent-Id header",
                moves: Vec<GroupMove>, "The areas, each with its new group (non-empty)",
                requester_agent_id: Option<String>, "Accepted for older programs, and changes nothing. An area in use can't move, whoever asks",
            },
            response: {
                moved: Vec<MovedGroupArea>, "The areas whose group changed, in the order asked for",
            },
            error: CreateMoveGroupsFeagiRequestMessageError,
        },
        "VoxelNeurons": { // cannot be implemented as is
            path: "voxel_neurons",
            description: "Same as reading voxel_neurons, but with a JSON body",
            alloc_only: true,
            payload: {
                cortical_id: String, "Base64 cortical area ID",
                x: u32,
                y: u32,
                z: u32,
                synapse_page: Option<u32>, "0-based synapse detail page (default 0)",
            },
            response: {
                cortical_id: CorticalIdentifierBase64,
                cortical_name: String,
                cortical_idx: u32,
                voxel_coordinate: [u32; 3],
                x: u32,
                y: u32,
                z: u32,
                synapse_page: u32,
                neuron_count: u64,
                neurons: Vec<serde_json::Value>, "Per-neuron property snapshots with outgoing_synapses / incoming_synapses",
            },
            error: {
                CorticalAreaNotFound: "No cortical area has that ID",
                IntrospectionUnavailable: "The engine cannot inspect neurons per voxel",
            },
        },
    },
    edit: {
        "CorticalArea": {
            path: "cortical_area",
            description: "Update properties of a cortical area (name, position, dimensions, neural parameters). Only what is given changes, and a key that can't be changed is refused by name. Neural values are applied first, then the dimensions, then name and position",
            alloc_only: true,
            flatten: true,
            payload: {
                author: ChangeAuthor, "change_agent_id: who asks. Over REST the X-FEAGI-Agent-Id header",
                edit: CorticalAreaEdit, "`cortical_id`, and whichever properties to change",
            },
            response: {
                result: CorticalAreaEdited,
            },
            error: EditCorticalAreaFeagiRequestMessageError,
        },
        "MultiCorticalArea": {
            path: "multi/cortical_area",
            description: "Update several cortical areas at once: shared changes apply to all, per-area changes override them. Areas are updated one by one, so if the connectome fails one, those before it stay updated. A wrong value, or a size that is refused, changes nothing",
            alloc_only: true,
            flatten: true,
            payload: {
                author: ChangeAuthor, "change_agent_id: who asks. Over REST the X-FEAGI-Agent-Id header",
                edit: MultiCorticalAreaEdit, "`cortical_id_list`, the changes to all of them, and under the ID of any of them the changes to only it",
            },
            response: {
                result: MultiCorticalAreaEdited,
            },
            error: EditCorticalAreaFeagiRequestMessageError,
        },
        "Reset": {
            path: "reset",
            description: "Reset runtime neural state (membrane potentials, refractory counters, FCL candidates) of cortical areas; genome and connections are unchanged",
            alloc_only: true,
            payload: {
                area_list: Vec<String>, "IDs of the areas to reset (non-empty)",
            },
            response: {
                message: String,
                results: Vec<CorticalAreaResetItem>, "Neurons reset per area",
            },
            error: {
                CorticalAreaNotFound: "No cortical area has one of the IDs",
                EmptyAreaList: "area_list is empty",
            },
        },
        "ResetWeights": {
            path: "reset_weights",
            description: "Give the synapses of every connection into the areas the weight they were made with, and forget their recent activity. Learned links stay, with the weight of a new one",
            alloc_only: true,
            payload: {
                area_list: Vec<CorticalIdentifierBase64>, "IDs of the areas (non-empty)",
            },
            response: {
                results: Vec<CorticalAreaResetWeightsItem>, "What was reset per area, in the order of the request",
            },
            error: EditResetWeightsFeagiRequestMessageError,
        },
        "LearningFrozen": {
            path: "learning_frozen",
            description: "Stop or start the learning of a memory area: its memories and the learned connections at it. What was learned stays",
            alloc_only: true,
            payload: {
                cortical_area: CorticalIdentifierBase64, "Memory area",
                frozen: bool, "true stops the learning",
            },
            response: {
                cortical_area: CorticalIdentifierBase64,
                frozen: bool,
            },
            error: {
                CorticalAreaNotFound: "No cortical area has that ID",
                NotAMemoryArea: "The cortical area is not a memory area. The learning of a connection is stopped on the connection",
                ConnectomeEditFailed: "The connectome did not take the change",
                EngineDamaged: "The connectome can't be edited any more, as an earlier edit left it in an unknown state",
            },
        },
        "Coord2d": {
            path: "coord_2d",
            description: "Update the 2D visualization coordinates of a cortical area (not yet implemented)",
            error: LegacyStubError,
        },
        "SuppressCorticalVisibility": {
            path: "suppress_cortical_visibility",
            description: "Hide or show cortical areas in visualizations (not yet implemented)",
            error: LegacyStubError,
        },
    },
    delete: {
        "CorticalArea": {
            path: "cortical_area",
            description: "Delete a cortical area with all its neurons and synapses",
            alloc_only: true,
            payload: {
                change_agent_id: Option<ChangeAuthorId>, "Who asks. Over REST the X-FEAGI-Agent-Id header",
                cortical_id: CorticalIdentifierBase64, "Base64 ID of the area to delete",
            },
            response: {
                message: String,
                modulators_without_driver: Option<ModulatorsWithoutDriver>, "The modulators that watched the area, if any",
            },
            error: DeleteCorticalAreaFeagiRequestMessageError,
        },
        "MultiCorticalArea": {
            path: "multi/cortical_area",
            description: "Delete several cortical areas. All are checked first, so one that can't be deleted refuses all",
            alloc_only: true,
            payload: {
                change_agent_id: Option<ChangeAuthorId>, "Who asks. Over REST the X-FEAGI-Agent-Id header",
                cortical_ids: Vec<CorticalIdentifierBase64>, "IDs of the areas to delete (non-empty)",
            },
            response: {
                message: String,
                cortical_ids: String, "IDs of the deleted areas, as asked for, separated by a comma and a space",
                modulators_without_driver: Option<ModulatorsWithoutDriver>, "The modulators that watched one of the areas, if any",
            },
            error: DeleteMultiCorticalAreaFeagiRequestMessageError,
        },
    },
}

// NOTES:
// - Bare array/map/scalar responses wrapped in one field: ipu, opu, ipu/opu types, id/name mappings, cortical_types, map_detailed, locations_2d, geometry, visibility, index_list, idx_mapping, neuron_count, cortical_name_location, (multi) properties, cortical_type_options.
// - Several old POSTs are really queries (cortical_name_location, cortical_area_properties, multi properties, voxel_neurons, cortical_type_options); kept under create to match the old methods.
// - multi/cortical_area_properties also accepted a bare ID array; only the {cortical_id_list} form is kept.
// - CorticalAreaInfo mirrors feagi-services' serialized CorticalAreaInfo; usize fields mapped to u32/u64.
// - cortical_map_detailed values and voxel neuron snapshots stay serde_json::Value (shape not fixed in old code).
// - GET parameter_schema: as the old reply, with the limits of this core. What an edit refuses is left out, and so are the short names it doesn't take.
// - geometry coordinates_2d came from free-form properties (default [0, 0]); typed as [i32; 2] by guess.
// - PUT cortical_area took a flat body of arbitrary property keys; now a flat body of the supported keys. Any other is refused by name, unless it is null or repeats what reading the area gives, as when the Brain Visualizer undoes a deletion.
// - PUT multi/cortical_area mixes shared keys and per-ID objects in one flat body, see MultiCorticalAreaEdit.
// - DELETE multi/cortical_area took a bare ID array; wrapped as cortical_ids.
// - POST cortical_area: `cortical_id` is actually the IPU/OPU type key, not an area ID. The Brain Visualizer also sends cortical_type_info, which is ignored.
// - GET ipu/list: alias of GET ipu.
// - GET opu/list: alias of GET opu.
// - GET mapping_restrictions: always returned an empty map; old untyped query HashMap<String, String> omitted.
// - POST mapping_restrictions: always returned an empty map; old untyped ignored body HashMap<String, String> omitted.
// - POST mapping_restrictions_between_areas: always returned an empty map; old untyped ignored body omitted.
// - PUT coord_2d: stub, always returned a "Not yet implemented" error; untyped ignored body omitted.
// - PUT suppress_cortical_visibility: stub, always returned a "Not yet implemented" error; untyped ignored body omitted.
// - POST batch_operations: stub, always returned processed = 0; bare array body wrapped as `operations`, items untyped.
// - DELETE bulk_delete: stub, always returned deleted_count = 0; bare ID array body wrapped as `cortical_ids`.
// - Errors other than the listed ones were generic internal errors in the old code.
