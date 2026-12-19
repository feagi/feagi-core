//! The version 7 genome as the chain of `feagi-evolutionary` leaves it (nested form), as typed
//! structs. Every struct has a catch-all map for keys it does not name. Those keys are only ever
//! counted and named in the report, never read.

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

/// A connection in the dictionary form (the fields of `mapping_rule_schema.rs`)
#[derive(Debug, Clone, Deserialize)]
pub struct RuleV7 {
    pub morphology_id: Option<String>,
    #[serde(rename = "postSynapticCurrent_multiplier")]
    pub post_synaptic_current_multiplier: Option<f64>,
    pub synaptic_delay_bursts: Option<f64>,
    pub synapse_attractivity: Option<f64>,
    pub plasticity_flag: Option<bool>,
    pub modulators: Option<ModulatorsV7>,
    #[serde(flatten)]
    pub other: CatchAll,
}

//endregion

//region Regions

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

/// The parameters of a morphology, whichever kind it is
#[derive(Debug, Clone, Default, Deserialize)]
pub struct MorphologyParametersV7 {
    /// Pairs of a source pattern and a destination pattern
    pub patterns: Option<Vec<(Vec<PatternToken>, Vec<PatternToken>)>>,
    pub vectors: Option<Vec<Vec<i64>>>,
    #[serde(flatten)]
    pub other: CatchAll,
}

/// One axis of a pattern. The same text forms as `PatternElement` of `feagi-evolutionary`
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(from = "RawToken")]
pub enum PatternToken {
    /// A number
    Exact(i64),
    /// `*`
    Wildcard,
    /// `?`
    Skip,
    /// `!`
    Exclude,
    /// `?+`, `?-`, `?+=` or `?-=`
    Direction,
    /// `?+N` or `?-N`
    Offset(i64),
    /// `?-A:?+B`
    RelativeRange,
    /// `N..M`
    AbsoluteRange,
    /// Text the old core does not read either
    Unreadable,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawToken {
    Number(i64),
    Text(String),
}

impl From<RawToken> for PatternToken {
    fn from(raw: RawToken) -> Self {
        match raw {
            RawToken::Number(number) => PatternToken::Exact(number),
            RawToken::Text(text) => PatternToken::from_text(&text),
        }
    }
}

impl PatternToken {
    /// The grammar of `PatternElement::parse_string` in `feagi-evolutionary` `runtime.rs`
    fn from_text(text: &str) -> Self {
        match text {
            "*" => return PatternToken::Wildcard,
            "?" => return PatternToken::Skip,
            "!" => return PatternToken::Exclude,
            "?+" | "?-" | "?+=" | "?-=" => return PatternToken::Direction,
            _ => {}
        }
        if let Some((low, high)) = text.split_once(':')
            && !high.contains(':')
            && relative_offset(low).is_some()
            && relative_offset(high).is_some()
        {
            return PatternToken::RelativeRange;
        }
        if let Some((low, high)) = text.split_once("..")
            && !high.contains("..")
            && low.parse::<i32>().is_ok()
            && high.parse::<i32>().is_ok()
        {
            return PatternToken::AbsoluteRange;
        }
        match relative_offset(text) {
            Some(offset) => PatternToken::Offset(i64::from(offset)),
            None => PatternToken::Unreadable,
        }
    }
}

/// The number of `?+N` or `?-N`
fn relative_offset(text: &str) -> Option<i32> {
    let rest = text.strip_prefix('?')?;
    if rest.is_empty() || matches!(rest, "+" | "-" | "+=" | "-=") {
        return None;
    }
    rest.parse::<i32>().ok()
}

//endregion

#[cfg(test)]
mod tests {
    use super::*;

    fn token(text: &str) -> PatternToken {
        serde_json::from_str(&format!("{text:?}")).expect("a token")
    }

    #[test]
    fn tokens_read_like_the_old_core_reads_them() {
        assert_eq!(token("*"), PatternToken::Wildcard);
        assert_eq!(token("?"), PatternToken::Skip);
        assert_eq!(token("!"), PatternToken::Exclude);
        assert_eq!(token("?+="), PatternToken::Direction);
        assert_eq!(token("?-3"), PatternToken::Offset(-3));
        assert_eq!(token("?+2"), PatternToken::Offset(2));
        assert_eq!(token("?-1:?+1"), PatternToken::RelativeRange);
        assert_eq!(token("2..5"), PatternToken::AbsoluteRange);
        assert_eq!(token("5"), PatternToken::Unreadable);
        assert_eq!(token("nonsense"), PatternToken::Unreadable);
        assert_eq!(serde_json::from_str::<PatternToken>("7").expect("a number"), PatternToken::Exact(7));
    }
}
