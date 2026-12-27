//! How requests name a learned mapping. Programs know it as a mapping with the one rule `associative_memory`, which the genome doesn't hold as
//! a connectivity rule: the memory area makes the links itself while the brain runs

use super::cortical_mapping::{asked_modulators, asked_properties, asked_settings, modulator_list_error, plastic_rule, with_modulators};
use super::memory_rule::{asks_for_nothing_else, built_in_morphology, memory_input_pairs, MEMORY_INPUT_RULE};
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::data::genomes::designer::{GenomeDesigner, MappingApplied, SetLearnedMappingError};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_basis::synapse_models::plasticity::PlasticityRuleError;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticPropertiesError;

/// The rule of a learned mapping
pub(in crate::feagi_genome) const LEARNED_RULE: &str = "associative_memory";

pub(super) fn learned_morphology() -> MorphologyDefinition {
    built_in_morphology(LEARNED_RULE)
}

pub(super) fn learned_pairs<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
) -> impl Iterator<Item = (CorticalIdentifier, CorticalIdentifier)> + '_ {
    graph.learned_mappings.keys().map(|pair| (pair.source, pair.destination))
}

/// The learned mapping between two areas as programs see it, if there is one
pub(super) fn learned_rule<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    source: CorticalIdentifier,
    destination: CorticalIdentifier,
) -> Option<MappingRule> {
    let learned = graph.learned_mapping(source, destination)?;
    let rule = plastic_rule(LEARNED_RULE.to_string(), &learned.properties, learned.delay);
    Some(with_modulators(rule, graph.modulator_names(&learned.modulators)))
}

/// Whether these rules are for [`edit_learned_mapping`]: one asks for a learned mapping, or there is one they would replace. No rules at all
/// is a deletion, which is the same for every kind of connection
pub(super) fn is_learned_edit<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
    source: CorticalIdentifier,
    destination: CorticalIdentifier,
    rules: &[MappingRule],
) -> bool {
    !rules.is_empty() && (rules.iter().any(|rule| rule.morphology_id == LEARNED_RULE) || graph.learned_mapping(source, destination).is_some())
}

/// Makes, changes or removes the learned mapping between two areas, as the rules ask. A memory input or a playback between the same areas is
/// a rule too, and must be in the list just as it is: one call changes one of them
pub(super) async fn edit_learned_mapping<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    source: CorticalIdentifier,
    destination: CorticalIdentifier,
    rules: &[MappingRule],
) -> Result<MappingApplied, EditMappingPropertiesFeagiRequestMessageError> {
    use EditMappingPropertiesFeagiRequestMessageError as Error;
    let mut learned = None;
    let mut inputs = 0;
    for rule in rules {
        match rule.morphology_id.as_str() {
            LEARNED_RULE if learned.is_some() => return Err(Error::OneLearnedConnection),
            LEARNED_RULE => learned = Some(rule),
            MEMORY_INPUT_RULE if !asks_for_nothing_else(rule) => return Err(Error::MemoryInputTakesNoSettings),
            MEMORY_INPUT_RULE => inputs += 1,
            _ => return Err(Error::InvalidMapping),
        }
    }
    let has_input = memory_input_pairs(graph).any(|pair| pair == (source, destination));
    if inputs != usize::from(has_input) {
        return Err(Error::MemoryConnectionsOneAtATime);
    }
    let Some(rule) = learned else {
        graph
            .remove_learned_mapping(source, destination)
            .await
            .map_err(|_| Error::MappingConflict)?;
        return Ok(MappingApplied::Rebuilt);
    };
    let (delay, mode) = asked_settings(rule)?;
    let modulators = asked_modulators(graph, rule)?;
    if !rule.plasticity_flag {
        return Err(Error::LearnedConnectionMustLearn);
    }
    let stored = graph.learned_mapping(source, destination).map(|learned| learned.properties.clone());
    let properties = asked_properties(rule, mode, stored.as_ref())?;
    graph
        .set_learned_mapping(source, destination, properties, delay, modulators)
        .await
        .map_err(|error| match error {
            SetLearnedMappingError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
            SetLearnedMappingError::SourceNotMemory(_) => Error::InvalidMapping,
            SetLearnedMappingError::Settings(error) => settings_error(error),
            SetLearnedMappingError::Modulators(error) => modulator_list_error(error),
            SetLearnedMappingError::LearningIntoRewardDriver(_) => Error::LearningIntoRewardDriver,
            SetLearnedMappingError::EngineDamaged | SetLearnedMappingError::Connectome(_) => Error::MappingConflict,
            SetLearnedMappingError::BoardRule(refused) => Error::BoardRule(refused.0),
        })
}

/// Which field the model can't learn with
pub(super) fn settings_error(error: SMV2VPlasticPropertiesError) -> EditMappingPropertiesFeagiRequestMessageError {
    use EditMappingPropertiesFeagiRequestMessageError as Error;
    match error {
        SMV2VPlasticPropertiesError::InvalidStartWeight(_) => Error::InvalidMapping,
        SMV2VPlasticPropertiesError::Rule(PlasticityRuleError::InvalidLearningRate(_)) => Error::InvalidPlasticityEta,
        SMV2VPlasticPropertiesError::Rule(PlasticityRuleError::InvalidMaxWeight(_)) => Error::InvalidMaxWeight,
    }
}
