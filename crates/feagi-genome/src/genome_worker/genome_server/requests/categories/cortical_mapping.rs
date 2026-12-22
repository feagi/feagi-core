//! Cortical mappings: the synaptic connection rules between a source and a destination cortical
//! area. Converted from the old `cortical_mapping` endpoints.

use crate::basis::error_words::ErrorWords;
use feagi_basis::feagi_basis_proc_common::define_request_message_category;
use std::collections::{BTreeMap, HashMap};
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifierBase64;
use super::cortical_area::ModulatorsWithoutDriver;

/// A plasticity number of a request. Brain Visualizer writes whole numbers as decimals (5.0), so both forms are read. The reply always
/// gives whole numbers
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum PlasticityNumber {
    Whole(i64),
    Decimal(f64),
}

impl PlasticityNumber {
    /// The whole number this is. None for a fraction, a number that is not finite, or one past what 64 bits hold
    pub fn whole(self) -> Option<i64> {
        match self {
            PlasticityNumber::Whole(number) => Some(number),
            PlasticityNumber::Decimal(number) => {
                // 2^63 is the first number past `i64::MAX`, and is held exactly
                let in_range = (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&number);
                (number.is_finite() && in_range && number.fract() == 0.0).then_some(number as i64)
            }
        }
    }
}

/// One connection rule of a mapping from a source to a destination cortical area
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct MappingRule {
    /// ID of the morphology defining the connection pattern
    pub morphology_id: String, // This is the name
    /// Scale applied to the morphology, per axis
    pub morphology_scalar: [i32; 3],
    /// Multiplier on the post synaptic current
    #[serde(rename = "postSynapticCurrent_multiplier")]
    pub post_synaptic_current_multiplier: f32,
    /// Whether plasticity is enabled (superseded by `plasticity_mode`)
    pub plasticity_flag: bool,
    /// Plasticity constant. May be left out for a connection that doesn't learn, where it has no effect. Replies always give it
    #[serde(default)]
    pub plasticity_constant: Option<PlasticityNumber>,
    /// Long term potentiation multiplier. May be left out for a connection that doesn't learn. Replies always give it
    #[serde(default)]
    pub ltp_multiplier: Option<PlasticityNumber>,
    /// Long term depression multiplier. May be left out for a connection that doesn't learn. Replies always give it
    #[serde(default)]
    pub ltd_multiplier: Option<PlasticityNumber>,
    /// Plasticity window in bursts. May be left out for a connection that doesn't learn. Replies always give it
    #[serde(default)]
    pub plasticity_window: Option<PlasticityNumber>,
    /// Names of the modulators that act on the connection, in the order their effects are combined. Absent is the same as empty, and takes away
    /// those it has. Replies leave it out if there are none
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modulators: Option<Vec<String>>,
    /// Synaptic delay in bursts, at least 1 (defaults to 1)
    #[serde(default = "default_synaptic_delay_bursts")]
    pub synaptic_delay_bursts: u64,
    /// Plasticity mode ("off" or "stdp", any case); when absent, derived from `plasticity_flag`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plasticity_mode: Option<String>,
    /// R-STDP eligibility trace decay in bursts
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eligibility_decay_bursts: Option<u64>,
    /// R-STDP reward source cortical area ID
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reward_source_area: Option<String>,
    /// R-STDP punishment source cortical area ID
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub punishment_source_area: Option<String>,
    /// Reward from a classifier instance. Refused as a reward source
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classifier_instance_reward: Option<String>,
    /// STDP / R-STDP weight ceiling. The genome holds 32 bits: a request is cut to that, and a reply gives the shortest decimal that is the
    /// same 32 bit number (the REST writer widens a 32 bit number to 64 bits, which would give 0.1 as 0.10000000149011612)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_weight: Option<f64>,
    /// Plasticity learning rate, held and given as `max_weight` is
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plasticity_eta: Option<f64>,
    /// What a one-sided firing does to a weight: "decrement" or "ignore", any case
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub one_sided_firing: Option<String>,
}

fn default_synaptic_delay_bursts() -> u64 {
    1
}

/// The JSON type of a field of a `MappingRule`
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MappingRuleFieldType {
    Boolean,
    Integer,
    Number,
    String,
    Array,
    /// One of a few texts
    Enum,
}

/// What a field of a `MappingRule` is when it is left out
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
pub enum MappingRuleFieldDefault {
    Flag(bool),
    Whole(i64),
    Decimal(f64),
    Text(String),
}

/// One field of a `MappingRule`, with the values `PUT mapping_properties` accepts
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MappingRuleField {
    #[serde(rename = "type")]
    pub field_type: MappingRuleFieldType,
    /// The lowest value. None if there is no limit
    pub min: Option<f64>,
    /// Whether `min` itself is refused. Only given if it is
    #[serde(default, skip_serializing_if = "core::ops::Not::not")]
    pub min_exclusive: bool,
    /// The highest value. None if there is no limit
    pub max: Option<f64>,
    /// None if the field is required, keeps its stored value, or has no effect when left out
    pub default: Option<MappingRuleFieldDefault>,
    /// The possible texts, in any case. Only given if the field has a fixed set of them
    #[serde(rename = "enum", default, skip_serializing_if = "Option::is_none")]
    pub possible_texts: Option<Vec<String>>,
    /// Whether changing only this field keeps the synapses and what they learned
    pub plasticity_only: bool,
}

/// How a replaced mapping was applied: only plasticity settings set where the connections stand, or axon bundles added or removed
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MappingApplyMode {
    /// Nothing changed, or only plasticity settings and modulators were set. Learned weights stay
    InPlace,
    /// Axon bundles were added or removed, so what was learned in them is gone
    Rebuilt,
}

/// Errors of resetting the weights of a connection. Written by hand, as generated errors have no kind of their own
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum EditResetMappingWeightsFeagiRequestMessageError {
    #[error("A cortical area does not exist")]
    CorticalAreaNotFound,
    #[error("There is no connection between the areas")]
    MappingNotFound,
    #[error("A connection that feeds a memory area, or plays it back, has no weights")]
    MemoryInputHasNoWeights,
    #[error("The connectome did not take the change")]
    ConnectomeEditFailed,
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    #[error("This function is not implemented!")]
    NotImplemented,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for EditResetMappingWeightsFeagiRequestMessageError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;

    fn kind(&self) -> feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageErrorKind {
        use feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageErrorKind as Kind;
        match self {
            Self::MappingNotFound => Kind::NotFound,
            Self::ConnectomeEditFailed => Kind::Internal,
            Self::EngineDamaged => Kind::Internal,
            _ => Kind::Invalid,
        }
    }
}

/// Errors the request "Replace the connection rules from one cortical area to another" can respond with. Written by hand, as generated
/// errors can't carry the words of the board rule
#[derive(Clone, Debug, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum EditMappingPropertiesFeagiRequestMessageError {
    #[error("A cortical area does not exist")]
    CorticalAreaNotFound,
    #[error("The mapping rules are invalid")]
    InvalidMapping,
    #[error("a connection that feeds a memory area is the one rule episodic_memory, with postSynapticCurrent_multiplier 1, synaptic_delay_bursts 1 and no learning or modulators")]
    MemoryInputTakesNoSettings,
    #[error("two areas have at most one connection with the rule associative_memory")]
    OneLearnedConnection,
    #[error("plasticity_flag must be true for the rule associative_memory. To stop its learning, use plasticity_frozen")]
    LearnedConnectionMustLearn,
    #[error("a connection with the rule episodic_memory between the same two areas must be sent as it is when the one with the rule associative_memory is changed, and can't be added or removed in the same call")]
    MemoryConnectionsOneAtATime,
    #[error("The mapping conflicts with the current connectome")]
    MappingConflict,
    #[error("synaptic_delay_bursts must be from 1 to 255")]
    UnsupportedSynapticDelay,
    #[error("morphology_scalar must be [1, 1, 1]: the genome can't hold other scalars yet")]
    UnsupportedMorphologyScalar,
    #[error("modulators has a name that no modulator of the genome has")]
    UnknownModulator,
    #[error("modulators has a name twice, or that of a modulator that acts on areas and not on connections")]
    InvalidModulators,
    #[error("A connection that learns can't go into an area that starts a reward for something that learns, as the brain could learn to reward itself")]
    LearningIntoRewardDriver,
    #[error("plasticity_mode must be off or stdp (any case) or absent: the genome holds no other kind of learning")]
    UnsupportedPlasticity,
    #[error("plasticity_mode must not be rstdp: the genome can't hold reward gated learning yet")]
    UnsupportedRewardGatedPlasticity,
    #[error("reward_source_area, punishment_source_area and classifier_instance_reward must be absent: they are not applied at runtime")]
    UnsupportedRewardSource,
    #[error("plasticity_constant was left out of a connection that learns, and no stored connection from the same area to the same area with the same morphology_id learns or is switched off, to keep it from")]
    MissingPlasticityConstant,
    #[error("ltp_multiplier was left out of a connection that learns, and no stored connection from the same area to the same area with the same morphology_id learns or is switched off, to keep it from")]
    MissingLtpMultiplier,
    #[error("ltd_multiplier was left out of a connection that learns, and no stored connection from the same area to the same area with the same morphology_id learns or is switched off, to keep it from")]
    MissingLtdMultiplier,
    #[error("plasticity_window was left out of a connection that learns, and no stored connection from the same area to the same area with the same morphology_id learns or is switched off, to keep it from")]
    MissingPlasticityWindow,
    #[error("plasticity_constant must be a whole number that fits 64 bits, as 5 or 5.0")]
    InvalidPlasticityConstant,
    #[error("ltp_multiplier and ltd_multiplier must be whole numbers from -128 to 127, as 2 or 2.0")]
    InvalidLtpLtdMultiplier,
    #[error("plasticity_window must be a whole number of bursts from 1 to 32767, as 3 or 3.0")]
    InvalidPlasticityWindow,
    #[error("plasticity_eta must be a number above 0 that a 32 bit float holds")]
    InvalidPlasticityEta,
    #[error("max_weight must be a number above 0 that a 32 bit float and the weights hold")]
    InvalidMaxWeight,
    #[error("eligibility_decay_bursts must be 0 or absent: it needs rstdp, which the genome can't hold yet")]
    InvalidEligibilityDecay,
    #[error("one_sided_firing must be decrement or ignore, in any case")]
    InvalidOneSidedFiring,
    /// The words of the board rule, which name the connections
    #[error("{0}")]
    BoardRule(ErrorWords),
    #[error("This function is not implemented!")]
    NotImplemented,
}

impl feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageError for EditMappingPropertiesFeagiRequestMessageError {
    const NOT_IMPLEMENTED: Self = Self::NotImplemented;

    fn kind(&self) -> feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageErrorKind {
        use feagi_basis::feagi_message::request::feagi_request_response_payloads::FeagiMessageErrorKind as Kind;
        match self {
            Self::BoardRule(_) => Kind::Conflict,
            _ => Kind::Invalid,
        }
    }
}

define_request_message_category! {
    category_name: "CorticalMapping",
    base_path: "v1/cortical_mapping",
    category_description: "Synaptic connection rules between a source and a destination cortical area",
    read: {
        "Mapping": {
            path: "mapping",
            description: "Get the raw stored connection rules from one cortical area to another",
            alloc_only: true,
            payload: {
                src_cortical_area: CorticalIdentifierBase64, "Source cortical area ID",
                dst_cortical_area: CorticalIdentifierBase64, "Destination cortical area ID",
            },
            response: {
                connections: Vec<serde_json::Value>, "Stored rules, in array or object form",
            },
            error: {
                CorticalAreaNotFound: "The source cortical area does not exist",
                InvalidStoredRule: "A stored rule is malformed",
            },
        },
        "MappingList": {
            path: "mapping_list",
            description: "Get every mapped [source, destination] cortical area pair",
            alloc_only: true,
            response: {
                mappings: Vec<[CorticalIdentifierBase64; 2]>, "[source area ID, destination area ID] pairs",
            },
        },
        "PlasticityFrozen": {
            path: "plasticity_frozen",
            description: "Get if the learning of a connection is stopped",
            alloc_only: true,
            payload: {
                src_cortical_area: CorticalIdentifierBase64, "Source cortical area ID",
                dst_cortical_area: CorticalIdentifierBase64, "Destination cortical area ID",
            },
            response: {
                src_cortical_area: CorticalIdentifierBase64, "Source cortical area ID",
                dst_cortical_area: CorticalIdentifierBase64, "Destination cortical area ID",
                frozen: Option<bool>, "None if there is no connection",
            },
            error: {
                CorticalAreaNotFound: "The source cortical area does not exist",
                IntrospectionUnavailable: "The connectome did not answer",
            },
        },
        "RuleSchema": {
            path: "rule_schema",
            description: "Get the fields of a connection rule, and the values each accepts",
            alloc_only: true,
            response: {
                fields: BTreeMap<String, MappingRuleField>, "Name of the field to what it accepts. A field the genome can't hold yet is not in it",
            },
        },
    },
    create: {
        "MappingProperties": {
            path: "mapping_properties",
            description: "Get the normalized connection rules from one cortical area to another",
            alloc_only: true,
            payload: {
                src_cortical_area: CorticalIdentifierBase64, "Source cortical area ID",
                dst_cortical_area: CorticalIdentifierBase64, "Destination cortical area ID",
            },
            response: {
                rules: Vec<MappingRule>, "Connection rules; empty if the areas are not mapped",
            },
            error: {
                CorticalAreaNotFound: "The source cortical area does not exist",
                InvalidStoredRule: "A stored rule is malformed",
            },
        },
        "Afferents": {
            path: "afferents",
            description: "Get the cortical areas mapping into a cortical area",
            alloc_only: true,
            payload: {
                cortical_area: CorticalIdentifierBase64, "ID of the cortical area to get the afferents of",
            },
            response: {
                cortical_areas: Vec<CorticalIdentifierBase64>, "Cortical area IDs",
            },
            error: {
                CorticalAreaNotFound: "The cortical area does not exist",
            },
        },
        "Efferents": {
            path: "efferents",
            description: "Get the cortical areas a cortical area maps to",
            alloc_only: true,
            payload: {
                cortical_area: CorticalIdentifierBase64, "ID of the cortical area to get the efferents of",
            },
            response: {
                cortical_areas: Vec<CorticalIdentifierBase64>, "Cortical area IDs",
            },
            error: {
                CorticalAreaNotFound: "The cortical area does not exist",
            },
        },
        "BatchUpdate": {
            path: "batch_update",
            description: "Batch update multiple cortical mappings",
            alloc_only: true,
            response: {
                message: String,
                updated_count: u64, "Number of mappings updated",
            },
        },
        "Mapping": {
            path: "mapping",
            description: "Create a cortical mapping",
            alloc_only: true,
            response: {
                message: String,
            },
        },
    },
    edit: {
        "MappingProperties": {
            path: "mapping_properties",
            description: "Replace the connection rules from one cortical area to another and regenerate synapses",
            alloc_only: true,
            payload: {
                src_cortical_area: CorticalIdentifierBase64, "Source cortical area ID",
                dst_cortical_area: CorticalIdentifierBase64, "Destination cortical area ID",
                mapping_string: Vec<MappingRule>, "New connection rules; empty removes the mapping",
            },
            response: {
                message: String,
                synapse_count: u64, "Number of synapses created",
                apply_mode: MappingApplyMode, "in_place if nothing changed or only plasticity settings and modulators were set, rebuilt if axon bundles were added or removed",
                src_region: Option<String>, "Always None for now",
                dst_region: Option<String>, "Always None for now",
            },
            error: EditMappingPropertiesFeagiRequestMessageError,
        },
        "Mapping": {
            path: "mapping",
            description: "Update a cortical mapping",
            alloc_only: true,
            response: {
                message: String,
            },
        },
        "PlasticityFrozen": {
            path: "plasticity_frozen",
            description: "Stop or start the learning of a connection. What was learned stays",
            alloc_only: true,
            payload: {
                src_cortical_area: CorticalIdentifierBase64, "Source cortical area ID",
                dst_cortical_area: CorticalIdentifierBase64, "Destination cortical area ID",
                frozen: bool, "true stops the learning",
            },
            response: {
                src_cortical_area: CorticalIdentifierBase64, "Source cortical area ID",
                dst_cortical_area: CorticalIdentifierBase64, "Destination cortical area ID",
                frozen: bool,
            },
            error: {
                CorticalAreaNotFound: "A cortical area does not exist",
                MappingNotFound: "There is no connection between the areas",
                MappingDoesNotLearn: "The connection has no rule that learns",
                ConnectomeEditFailed: "The connectome did not take the change",
                EngineDamaged: "The connectome can't be edited any more, as an earlier edit left it in an unknown state",
            },
        },
        "ResetMappingWeights": {
            path: "reset_weights",
            description: "Give the synapses of a connection the weight they were made with, and forget their recent activity. Learned links stay, with the weight of a new one",
            alloc_only: true,
            payload: {
                src_cortical_area: CorticalIdentifierBase64, "Source cortical area ID",
                dst_cortical_area: CorticalIdentifierBase64, "Destination cortical area ID",
            },
            response: {
                src_cortical_area: CorticalIdentifierBase64, "Source cortical area ID",
                dst_cortical_area: CorticalIdentifierBase64, "Destination cortical area ID",
                synapses_reset: u64, "0 for a connection that does not learn",
                weight: f32, "The weight they have now",
            },
            error: EditResetMappingWeightsFeagiRequestMessageError,
        },
    },
    delete: {
        "Mapping": {
            path: "mapping",
            description: "Delete the mapping from one cortical area to another, pruning its synapses",
            alloc_only: true,
            payload: {
                src_cortical_area: CorticalIdentifierBase64, "Source cortical area ID",
                dst_cortical_area: CorticalIdentifierBase64, "Destination cortical area ID",
            },
            response: {
                message: String,
                src_cortical_area: CorticalIdentifierBase64,
                dst_cortical_area: CorticalIdentifierBase64,
                synapse_count: u64, "Synapses remaining between the areas",
                modulators_without_driver: Option<ModulatorsWithoutDriver>, "The modulators that watched the twin that went with a memory input, if any",
            },
            error: {
                CorticalAreaNotFound: "A cortical area does not exist",
                MappingConflict: "The deletion conflicts with the current connectome",
            },
        },
    },
}

// NOTES:
// MappingProperties (POST) is really a read; it lives in `create` because the old endpoint was POST.
// MappingProperties: old response was a bare array; wrapped in `rules`.
// MappingList: old response was a bare Vec<Vec<String>>; wrapped in `mappings` and typed as pairs.
// read Mapping: `connections` left untyped; stored rules may be arrays or objects. Returned {} (no field) if no mappings.
// RuleSchema: as the old reply, with the ranges of this core. The old key `exclusive_min` is `min_exclusive` here, the name its reader (the Studio Trainer) looks for. The modulators and reward fields are left out, as an edit refuses them.
// MappingRule plasticity numbers: Option, so that "left out" differs from 0: for a connection that learns a number left out keeps the stored value, and is refused if there is none. They take a whole number or a decimal (BV writes 5.0).
// MappingRule.morphology_scalar typed [i32; 3] (guessed; old code passed the JSON value through).
// edit MappingProperties: old code also accepted rules in positional array form; only object form is modelled.
// delete Mapping: src/dst were URL query params in the old DELETE; now payload fields.
// synapse_count typed u64 (old type was usize).
// POST afferents: was an unimplemented stub with an unknown payload, so `cortical_area` is new; old response was a bare Vec<String>, wrapped in `cortical_areas`.
// POST efferents: was an unimplemented stub with an unknown payload, so `cortical_area` is new; old response was a bare Vec<String>, wrapped in `cortical_areas`.
// POST batch_update: unimplemented stub; old payload was a bare array of string maps, wrapped in `updates`.
// POST mapping: unimplemented stub, payload unknown; response only had `message`.
// PUT mapping: unimplemented stub, payload unknown; response only had `message`.
