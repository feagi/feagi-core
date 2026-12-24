//! Learned connections: an `associative_memory` rule from a memory area becomes a learned mapping of the new core.
//! Its numbers are read as the numbers of connections that learn are (`plastic.rs`), through the same bridge, and
//! the connection is made associative here. A connection the old core would not make, or whose modulators are not carried,
//! is skipped with its own reason.

use crate::constants::*;
use crate::input::{ConnectionV7, RuleV7};
use crate::modulators::ModulatorPlan;
use crate::plastic::properties_of;
use crate::rules::read_delay;
use feagi_connectome::connectome_basis::modulation::ModulatorTarget;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    SMV2VPlasticDataAxonBundleProperties, plastic_generator_parameters,
};
use feagi_genome::basis::modulator::ModulatorID;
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
    Skip(&'static str),
}

/// The settings of one learned connection, as far as the connection alone says them
fn settings_of(rule: &RuleV7, modulators: &ModulatorPlan) -> Result<LearnedSettings, &'static str> {
    let delay = read_delay(rule)?;
    let listed = modulators.list(rule.modulators.as_ref(), Some(ModulatorTarget::Mapping));
    if listed.misses_one {
        return Err(SKIP_CONNECTION_MODULATORS);
    }
    let multiplier = rule.post_synaptic_current_multiplier.unwrap_or(DEFAULT_MULTIPLIER) as f32;
    if !multiplier.is_finite() {
        return Err(SKIP_CONNECTION_MULTIPLIER);
    }
    let mut properties = properties_of(rule, multiplier).map_err(|reason| match reason {
        SKIP_CONNECTION_PLASTIC_NO_WINDOW => SKIP_CONNECTION_LEARNED_NO_WINDOW,
        SKIP_CONNECTION_PLASTIC_SOURCE_AREA | SKIP_CONNECTION_PLASTIC_CLASSIFIER_REWARD => reason,
        _ => SKIP_CONNECTION_LEARNED_NUMBERS_REFUSED,
    })?;
    // The old connection it comes from was a memory connection
    properties.rule.is_associative = true;
    plastic_generator_parameters::<SMV2VPlasticFloat32Definition>(properties.clone()).map_err(|_| SKIP_CONNECTION_LEARNED_NUMBERS_REFUSED)?;
    Ok(LearnedSettings {
        properties,
        delay,
        modulators: listed.ids,
    })
}

/// Judges the learned connections of one pair of areas, by their place in the list of the pair. The old core keeps one set of
/// settings per pair, from the last rule, so the last rule's settings hold for the whole pair: rules with the same settings
/// make one mapping, and rules with other settings are all skipped. A connection that is skipped for itself (no window, a
/// number refused, modulators) cannot be told which settings it would have had, so if any rule of the pair is skipped for
/// itself, the readable rules of that pair are skipped too, with `SKIP_CONNECTION_LEARNED_PAIR_DIFFERS`. The old core reads
/// only the dictionary form, so a connection in another form is not one of the pair
pub fn judge_learned_pair(connections: &[ConnectionV7], modulators: &ModulatorPlan) -> BTreeMap<usize, LearnedVerdict> {
    let mut verdicts = BTreeMap::new();
    let mut any_skipped_for_itself = false;
    let mut readable: Vec<(usize, LearnedSettings)> = Vec::new();
    for (position, connection) in connections.iter().enumerate() {
        if connection.rule_name() != Some(ASSOCIATIVE_RULE) {
            continue;
        }
        let ConnectionV7::Rule(rule) = connection else {
            verdicts.insert(position, LearnedVerdict::Skip(SKIP_CONNECTION_LEGACY_FORM));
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
            (false, _) => LearnedVerdict::Skip(SKIP_CONNECTION_LEARNED_PAIR_DIFFERS),
        };
        verdicts.insert(position, verdict);
    }
    verdicts
}
