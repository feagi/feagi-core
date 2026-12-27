//! Converts `associative_memory` rules from memory areas to learned mappings; refused or unsupported ones are skipped with a reason.

use crate::migrator_legacy_v7::constants::*;
use crate::migrator_legacy_v7::input::{ConnectionV7, RuleV7};
use crate::migrator_legacy_v7::modulators::ModulatorPlan;
use crate::migrator_legacy_v7::plastic::properties_of;
use crate::migrator_legacy_v7::rules::read_delay;
use crate::migrator_legacy_v7::skip_reason::SkipReason;
use crate::feagi_connectome::connectome_basis::modulation::ModulatorTarget;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    SMV2VPlasticDataAxonBundleProperties, plastic_generator_parameters,
};
use crate::feagi_genome::basis::modulator::ModulatorID;
use std::collections::BTreeMap;

/// What a learned mapping is made from
#[derive(Debug, Clone, PartialEq)]
pub struct LearnedSettings {
    pub properties: SMV2VPlasticDataAxonBundleProperties,
    pub delay: SynapticDelay,
    pub modulators: Vec<ModulatorID>,
}

/// What a pair of areas makes of one of its learned connections
#[derive(Debug, Clone, PartialEq)]
pub enum LearnedVerdict {
    /// The learned mapping of the pair is made from this connection's settings
    Make(LearnedSettings),
    /// An earlier connection of the pair makes the mapping, with the same settings
    SameAsEarlier,
    Skip(SkipReason),
}

/// The settings of one learned connection, as far as the connection alone says them
fn settings_of(rule: &RuleV7, modulators: &ModulatorPlan) -> Result<LearnedSettings, SkipReason> {
    let delay = read_delay(rule)?;
    let listed = modulators.list(rule.modulators.as_ref(), Some(ModulatorTarget::Mapping));
    if listed.misses_one {
        return Err(SkipReason::ConnectionModulators);
    }
    let multiplier = rule.post_synaptic_current_multiplier.unwrap_or(DEFAULT_MULTIPLIER) as f32;
    if !multiplier.is_finite() {
        return Err(SkipReason::ConnectionMultiplier);
    }
    let mut properties = properties_of(rule, multiplier).map_err(|reason| match reason {
        SkipReason::ConnectionPlasticNoWindow => SkipReason::ConnectionLearnedNoWindow,
        SkipReason::ConnectionPlasticSourceArea | SkipReason::ConnectionPlasticClassifierReward => reason,
        _ => SkipReason::ConnectionLearnedNumbersRefused,
    })?;
    // The old connection it comes from was a memory connection
    properties.rule.is_associative = true;
    plastic_generator_parameters::<SMV2VPlasticFloat32Definition>(properties.clone()).map_err(|_| SkipReason::ConnectionLearnedNumbersRefused)?;
    Ok(LearnedSettings {
        properties,
        delay,
        modulators: listed.ids,
    })
}

/// Judges one pair's learned connections: the last rule's settings hold for all; differing settings, or a readable rule beside one skipped
/// for itself, are skipped.
pub fn judge_learned_pair(connections: &[ConnectionV7], modulators: &ModulatorPlan) -> BTreeMap<usize, LearnedVerdict> {
    let mut verdicts = BTreeMap::new();
    let mut any_skipped_for_itself = false;
    let mut readable: Vec<(usize, LearnedSettings)> = Vec::new();
    for (position, connection) in connections.iter().enumerate() {
        if connection.rule_name() != Some(ASSOCIATIVE_RULE) {
            continue;
        }
        let ConnectionV7::Rule(rule) = connection else {
            verdicts.insert(position, LearnedVerdict::Skip(SkipReason::ConnectionLegacyForm));
            continue;
        };
        match settings_of(rule, modulators) {
            Ok(settings) => readable.push((position, settings)),
            Err(reason) => {
                any_skipped_for_itself = true;
                verdicts.insert(position, LearnedVerdict::Skip(reason));
            }
        }
    }
    let all_same = !any_skipped_for_itself && readable.windows(2).all(|two| two[0].1 == two[1].1);
    for (number, (position, settings)) in readable.into_iter().enumerate() {
        let verdict = match (all_same, number) {
            (true, 0) => LearnedVerdict::Make(settings),
            (true, _) => LearnedVerdict::SameAsEarlier,
            (false, _) => LearnedVerdict::Skip(SkipReason::ConnectionLearnedPairDiffers),
        };
        verdicts.insert(position, verdict);
    }
    verdicts
}
