//! How requests name a memory input. Programs know it as a mapping with the one rule `episodic_memory`, which the genome doesn't hold as a
//! connectivity rule: the memory area watches the source, and there are no synapses

use super::cortical_mapping::fixed_rule;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::data::genomes::designer::{CreateMemoryInputError, GenomeDesigner, MappingApplied};
use crate::feagi_genome::genome_worker::genome_server::requests::categories::prelude::*;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;

/// The rule of a memory input, and of the playback from the memory area to its twin
pub(super) const MEMORY_INPUT_RULE: &str = "episodic_memory";

/// The only strength the rule is given and accepted with, as it has no effect
const NO_EFFECT_MULTIPLIER: f32 = 1.0;

/// The rule as programs see it on a memory input
pub(super) fn memory_input_rule() -> MappingRule {
    fixed_rule(MEMORY_INPUT_RULE.to_string(), NO_EFFECT_MULTIPLIER, SynapticDelay::SHORTEST)
}

/// The rule as one of the morphologies, beside those the genome holds
pub(super) fn memory_input_morphology() -> MorphologyDefinition {
    built_in_morphology(MEMORY_INPUT_RULE)
}

/// A rule the genome doesn't hold, as a morphology
pub(super) fn built_in_morphology(name: &str) -> MorphologyDefinition {
    MorphologyDefinition {
        name: name.to_string(),
        morphology_type: "functions".to_string(),
        // Programs refuse to rename and delete those of class core
        class: "core".to_string(),
        parameters: MorphologyDefinitionParameters::Functions(),
        source: "genome".to_string(),
    }
}

/// Every pair of areas the rule connects: each source with its memory area, and each memory area with the twins that play it back
pub(super) fn memory_input_pairs<FIQ: FeagiIndexQuantization>(
    graph: &GenomeDesigner<FIQ>,
) -> impl Iterator<Item = (CorticalIdentifier, CorticalIdentifier)> + '_ {
    graph
        .memory_inputs
        .iter()
        .flat_map(|(id, input)| core::iter::once((id.source, id.memory)).chain(input.twin.map(|twin| (id.memory, twin))))
}

/// Makes the memory input the rules ask for. The rule must be the only one, and can't ask for anything else
pub(super) async fn create_memory_input<FIQ: FeagiIndexQuantization>(
    graph: &mut GenomeDesigner<FIQ>,
    source: CorticalIdentifier,
    memory: CorticalIdentifier,
    rules: &[MappingRule],
    twin: Option<CorticalIdentifier>,
) -> Result<MappingApplied, EditMappingPropertiesFeagiRequestMessageError> {
    use EditMappingPropertiesFeagiRequestMessageError as Error;
    let [rule] = rules else { return Err(Error::MemoryInputTakesNoSettings) };
    if !asks_for_nothing_else(rule) {
        return Err(Error::MemoryInputTakesNoSettings);
    }
    let made = graph.create_memory_input(source, memory, twin).await.map_err(|error| match error {
        CreateMemoryInputError::CorticalAreaNotFound(_) => Error::CorticalAreaNotFound,
        CreateMemoryInputError::DestinationNotMemory(_) | CreateMemoryInputError::OwnSource(_) | CreateMemoryInputError::NoTwinPossible(_) => {
            Error::InvalidMapping
        }
        CreateMemoryInputError::TooManyTwins(_)
        | CreateMemoryInputError::InvalidCorticalID(_)
        | CreateMemoryInputError::CollidingCorticalID(_)
        | CreateMemoryInputError::EngineDamaged
        | CreateMemoryInputError::InputRefused(_)
        | CreateMemoryInputError::Connectome(_) => Error::MappingConflict,
        CreateMemoryInputError::BoardRule(refused) => Error::BoardRule(refused.0),
    })?;
    Ok(if made { MappingApplied::Rebuilt } else { MappingApplied::InPlace })
}

/// The numbers beside `plasticity_flag: false` have no effect and are ignored, as for any other rule
pub(super) fn asks_for_nothing_else(rule: &MappingRule) -> bool {
    rule.morphology_id == MEMORY_INPUT_RULE
        && rule.morphology_scalar == [1, 1, 1]
        && rule.post_synaptic_current_multiplier == NO_EFFECT_MULTIPLIER
        && rule.synaptic_delay_bursts == u64::from(SynapticDelay::SHORTEST.bursts())
        && !rule.plasticity_flag
        && rule.modulators.as_ref().is_none_or(|modulators| modulators.is_empty())
        && rule.reward_source_area.is_none()
        && rule.punishment_source_area.is_none()
        && rule.classifier_instance_reward.is_none()
}
