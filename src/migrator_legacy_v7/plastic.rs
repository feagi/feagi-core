//! Reads learning connections as the old core does into plastic mapping properties; refused or classifier ones are skipped with a reason.

use crate::migrator_legacy_v7::constants::*;
use crate::migrator_legacy_v7::skip_reason::SkipReason;
use crate::migrator_legacy_v7::input::{read_text, ConnectionV7, Lenient, RuleV7};
use crate::migrator_legacy_v7::memory::is_rule_of;
use crate::migrator_legacy_v7::plastic_numbers::{plastic_properties_from_legacy_numbers, LegacyPlasticNumbers};
use crate::feagi_connectome::connectome_basis::synapse_models::plasticity::OneSidedFiring;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapperEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    plastic_generator_parameters, PlasticityMode, SMV2VPlasticDataAxonBundleProperties, SMV2VPlasticQuantEnum,
};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::VoxelToVoxelSynaptogenesisGenerator;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;

/// The mode text of a rule, as the old core reads it (`connectome_manager.rs`, where `plasticity_mode` is matched
/// without regard to case; a missing or not-text value means stdp)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModeText {
    Off,
    Stdp,
    Rstdp,
    Unknown,
}

fn mode_text(rule: &RuleV7) -> ModeText {
    match read_text(&rule.plasticity_mode) {
        None => ModeText::Stdp,
        Some(text) if text.eq_ignore_ascii_case("rstdp") || text.eq_ignore_ascii_case("r-stdp") => ModeText::Rstdp,
        Some(text) if text.eq_ignore_ascii_case("stdp") => ModeText::Stdp,
        Some(text) if text.eq_ignore_ascii_case("off") => ModeText::Off,
        Some(_) => ModeText::Unknown,
    }
}

fn number(field: &Option<Lenient<f64>>) -> Option<f64> {
    field.as_ref().and_then(Lenient::get).copied()
}

/// A text option the old core reads: None when it is missing or null
fn option_text(field: &Option<Lenient<String>>) -> Option<Option<&str>> {
    field.as_ref().map(|lenient| lenient.get().map(String::as_str))
}

/// Whether the connection takes reward from a source area or a classifier instance. The old core turns the first two
/// into modulators when it loads a file (`v3_to_v4.rs`), and reads the third as a modulator too
fn names_reward_source(rule: &RuleV7) -> Option<SkipReason> {
    let named = |field: &Option<Lenient<String>>| read_text(field).is_some();
    if named(&rule.reward_source_area) || named(&rule.punishment_source_area) {
        return Some(SkipReason::ConnectionPlasticSourceArea);
    }
    named(&rule.classifier_instance_reward).then_some(SkipReason::ConnectionPlasticClassifierReward)
}

/// The properties of the plastic mapping an old connection that learns becomes. `multiplier` is the signed one
/// of the connection, already checked
pub fn properties_of(rule: &RuleV7, multiplier: f32) -> Result<SMV2VPlasticDataAxonBundleProperties, SkipReason> {
    if let Some(reason) = names_reward_source(rule) {
        return Err(reason);
    }
    // The old core reads the window as a whole number or a fraction cut off, and refuses a connection without one
    // (`json_number_as_usize_for_stdp`); a window of 0 comes out of a request that left it out
    let window = number(&rule.plasticity_window).map_or(0, |window| window as u64);
    if window == 0 {
        return Err(SkipReason::ConnectionPlasticNoWindow);
    }
    let [Some(constant), Some(ltp), Some(ltd)] =
        [&rule.plasticity_constant, &rule.ltp_multiplier, &rule.ltd_multiplier].map(|field| number(field).map(|value| value as i64))
    else {
        return Err(SkipReason::ConnectionPlasticNumberMissing);
    };
    let (Ok(ltp_multiplier), Ok(ltd_multiplier)) = (i8::try_from(ltp), i8::try_from(ltd)) else {
        return Err(SkipReason::ConnectionPlasticValueRefused);
    };
    let mode_text = mode_text(rule);
    let mode = match mode_text {
        ModeText::Off => PlasticityMode::Off,
        ModeText::Stdp => PlasticityMode::CoFiring,
        ModeText::Rstdp => PlasticityMode::RewardGated,
        ModeText::Unknown => return Err(SkipReason::ConnectionPlasticModeUnknown),
    };
    // `as_u64`: a fraction, a negative number or a text is 0. A number past 32 bits is refused
    let eligibility_decay_bursts = rule
        .eligibility_decay_bursts
        .as_ref()
        .and_then(Lenient::get)
        .and_then(|decay| decay.whole())
        .map_or(Ok(0), u32::try_from)
        .map_err(|_| SkipReason::ConnectionPlasticDecayTooLong)?;
    if mode_text != ModeText::Rstdp && eligibility_decay_bursts != 0 {
        return Err(SkipReason::ConnectionPlasticOptionNotForMode);
    }
    let max_weight = match rule.max_weight.as_ref() {
        None => None,
        Some(given) => {
            if mode_text == ModeText::Off {
                return Err(SkipReason::ConnectionPlasticOptionNotForMode);
            }
            match given.get() {
                Some(&limit) if limit > 0.0 => {
                    // As the old core, which takes a limit past what 32 bits hold as no limit
                    Some(limit as f32).filter(|limit| limit.is_finite())
                }
                _ => return Err(SkipReason::ConnectionPlasticValueRefused),
            }
        }
    };
    let eta = match rule.plasticity_eta.as_ref() {
        None => 1.0,
        Some(given) => {
            if mode_text == ModeText::Off {
                return Err(SkipReason::ConnectionPlasticOptionNotForMode);
            }
            match given.get() {
                Some(&eta) if eta > 0.0 && eta <= f64::from(f32::MAX) => eta as f32,
                _ => return Err(SkipReason::ConnectionPlasticValueRefused),
            }
        }
    };
    let one_sided_firing = match option_text(&rule.one_sided_firing) {
        None => OneSidedFiring::Weakens,
        Some(Some(text)) if text.eq_ignore_ascii_case("decrement") => OneSidedFiring::Weakens,
        Some(Some(text)) if text.eq_ignore_ascii_case("ignore") => OneSidedFiring::IsIgnored,
        Some(_) => return Err(SkipReason::ConnectionPlasticValueRefused),
    };
    plastic_properties_from_legacy_numbers(&LegacyPlasticNumbers {
        mode,
        multiplier,
        window: u32::try_from(window).unwrap_or(u32::MAX),
        constant,
        ltp_multiplier,
        ltd_multiplier,
        eligibility_decay_bursts,
        eta,
        max_weight,
        one_sided_firing,
    })
    .map_err(|_| SkipReason::ConnectionPlasticNewRuleRefuses)
}

/// The synapse data of an entry that learns: the mapper and the properties, as a generator
pub fn plastic_synaptogenesis_of(
    mapper: ConnectivityRuleMapperEnum<crate::migrator_legacy_v7::constants::Fiq>,
    properties: SMV2VPlasticDataAxonBundleProperties,
) -> Result<SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<crate::migrator_legacy_v7::constants::Fiq>>, SkipReason> {
    let parameters =
        plastic_generator_parameters::<SMV2VPlasticFloat32Definition>(properties).map_err(|_| SkipReason::ConnectionPlasticNewRuleRefuses)?;
    let generator = VoxelToVoxelSynaptogenesisGenerator::<crate::migrator_legacy_v7::constants::Fiq, SMV2VPlasticFloat32Definition>::new(mapper, parameters);
    Ok(SMV2VPlasticQuantEnum::Float32(generator.into_storage_or_generator_enum()).into())
}

//region The pair of areas

/// What the connections between two areas say together. The old core keeps one set of learning settings per pair
/// of areas, from the last learning rule, and uses it for every synapse of the pair (`npu.rs`)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairLearning {
    /// No rule learns, or all that learn say the same and none is fixed
    Consistent,
    /// A rule learns and another does not
    Mixed,
    /// Rules learn with different settings
    SettingsDiffer,
}

impl PairLearning {
    /// Why every connection of the pair is skipped, if it is
    pub fn skip_reason(self) -> Option<SkipReason> {
        match self {
            PairLearning::Consistent => None,
            PairLearning::Mixed => Some(SkipReason::ConnectionPlasticPairMixed),
            PairLearning::SettingsDiffer => Some(SkipReason::ConnectionPlasticPairDiffers),
        }
    }
}

/// Everything of a learning rule that the old core would use, as read, for comparing two rules
#[derive(Debug, Clone, PartialEq)]
struct Settings {
    mode: ModeText,
    window: u64,
    numbers: [Option<i64>; 3],
    eligibility_decay_bursts: u64,
    eta: Option<u64>,
    max_weight: Option<u64>,
    one_sided_firing: Option<String>,
    /// The modulators in their order, as the last rule's hold for all synapses of the pair
    modulators: Vec<String>,
    /// A source area or a classifier instance: another group of synapses in the old core
    reward_wiring: bool,
}

/// A rule of the old core that learns: flagged, and not off. A rule in mode off is never registered
fn learns(rule: &RuleV7) -> bool {
    rule.plasticity_flag == Some(true) && mode_text(rule) != ModeText::Off
}

fn settings_of(rule: &RuleV7) -> Settings {
    Settings {
        mode: mode_text(rule),
        window: number(&rule.plasticity_window).map_or(0, |window| window as u64),
        numbers: [&rule.plasticity_constant, &rule.ltp_multiplier, &rule.ltd_multiplier].map(|field| number(field).map(|value| value as i64)),
        eligibility_decay_bursts: rule
            .eligibility_decay_bursts
            .as_ref()
            .and_then(Lenient::get)
            .and_then(|decay| decay.whole())
            .unwrap_or(0),
        eta: number(&rule.plasticity_eta).map(f64::to_bits),
        max_weight: number(&rule.max_weight).map(f64::to_bits),
        one_sided_firing: read_text(&rule.one_sided_firing).map(str::to_ascii_lowercase),
        modulators: rule.modulators.as_ref().and_then(|list| list.names()).into_iter().flatten().map(str::to_string).collect(),
        reward_wiring: names_reward_source(rule).is_some(),
    }
}

/// Whether the old core reads the connection as a memory rule. Those are converted in `memory.rs`
fn is_memory_rule(connection: &ConnectionV7) -> bool {
    is_rule_of(connection, &FEEDING_RULES) || is_rule_of(connection, &REPLAY_RULES) || connection.rule_name() == Some(ASSOCIATIVE_RULE)
}

/// Judges the connections of one pair of areas. All old rules of the pair count, those that are skipped for
/// another reason included. The old core reads only rules in the dictionary form
pub fn judge_pair(connections: &[ConnectionV7]) -> PairLearning {
    let mut fixed = 0usize;
    let mut learning: Vec<Settings> = Vec::new();
    for connection in connections {
        let ConnectionV7::Rule(rule) = connection else { continue };
        if is_memory_rule(connection) {
            continue;
        }
        if learns(rule) {
            learning.push(settings_of(rule));
        } else {
            fixed += 1;
        }
    }
    if learning.is_empty() {
        PairLearning::Consistent
    } else if fixed > 0 {
        PairLearning::Mixed
    } else if learning.windows(2).any(|two| two[0] != two[1]) {
        PairLearning::SettingsDiffer
    } else {
        PairLearning::Consistent
    }
}

//endregion
