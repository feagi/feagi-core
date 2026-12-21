//! Editing the mappings between cortical areas in the genome and the connectome together

use super::{GenomeConnectomeEditError, GenomeDesigner};
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::cortical_mapping::voxel_to_voxel::CorticalMappingVoxelToVoxelIdentifier;
use feagi_basis::parallelism::feagi_channel::request_response_channel::feagi_request_response_error::FeagiRequestResponseError;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::EngineAxonBundleIndex;
use feagi_connectome::connectome_burst::burst_basis::connectome_editing::{ConnectomeEditCheckAxonBundleRemoval, ConnectomeEditResultantEnum};
use feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::{ConnectomeReshapeStepAxonBundleRemove, ConnectomeReshapeStepResultantEnum};

/// Why a mapping could not be deleted. Each, except `Connectome`, is found before anything is changed
#[derive(Debug, thiserror::Error)]
pub(crate) enum DeleteMappingError<FIQ: FeagiIndexQuantization> {
    #[error("Cortical area of ID {0} does not exist")]
    CorticalAreaNotFound(CorticalIdentifier),
    /// A memory input holds no synapses, and the connectome has no step yet that takes one away
    #[error("The connection from {from} to {to} is a memory input, and memory inputs can't be edited yet")]
    MemoryInputNotEditable { from: CorticalIdentifier, to: CorticalIdentifier },
    #[error("The connectome refuses to remove an axon bundle of the mapping from {from} to {to}")]
    EngineRefusedRemoval { from: CorticalIdentifier, to: CorticalIdentifier },
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    /// The connectome failed after some of the axon bundles were removed
    #[error(transparent)]
    Connectome(GenomeConnectomeEditError<FIQ>),
}

impl<FIQ: FeagiIndexQuantization> From<GenomeConnectomeEditError<FIQ>> for DeleteMappingError<FIQ> {
    fn from(error: GenomeConnectomeEditError<FIQ>) -> Self {
        match error {
            GenomeConnectomeEditError::EngineDamaged => Self::EngineDamaged,
            other => Self::Connectome(other),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Deletes the mapping from one area to another, with every synapse of it. A pair that has no mapping is left as it is. Everything is
    /// checked first, so a refusal changes nothing. The connectome is paused for the edit, and resumed at the end
    pub(crate) async fn delete_mapping(
        &mut self,
        source: CorticalIdentifier,
        destination: CorticalIdentifier,
    ) -> Result<(), DeleteMappingError<FIQ>> {
        if self.is_engine_damaged {
            return Err(DeleteMappingError::EngineDamaged);
        }
        for id in [&source, &destination] {
            if !self.cortical_areas.contains_key(id) {
                return Err(DeleteMappingError::CorticalAreaNotFound(*id));
            }
        }
        if self.is_memory_input_pair(&source, &destination) {
            return Err(DeleteMappingError::MemoryInputNotEditable { from: source, to: destination });
        }
        let pair = CorticalMappingVoxelToVoxelIdentifier { source, destination };
        let Some((_, context)) = self.mappings_voxel_to_voxel.get(&pair) else {
            return Ok(());
        };
        let mut bundles: Vec<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>> = context.axon_bundle_indexes.values().copied().collect();
        bundles.sort_by_key(|bundle| bundle.quant_to_usize());

        // Asked of the connectome without pausing it
        for bundle in &bundles {
            let refusal = match self.request_edit(ConnectomeEditCheckAxonBundleRemoval { bundle: *bundle }.into()).await? {
                ConnectomeEditResultantEnum::CheckAxonBundleRemoval(answer) => answer.0,
                _ => return Err(GenomeConnectomeEditError::from(FeagiRequestResponseError::UnexpectedResponse).into()),
            };
            if refusal.is_some() {
                return Err(DeleteMappingError::EngineRefusedRemoval { from: source, to: destination });
            }
        }

        let edit_paused = self.edit_will_pause();
        let mut result: Result<(), DeleteMappingError<FIQ>> = Ok(());
        for bundle in &bundles {
            if let Err(error) = self.remove_axon_bundle(*bundle).await {
                result = Err(error.into());
                break;
            }
        }
        if result.is_ok() {
            self.forget_mapping(&pair);
        }
        let resumed = self.resume_after_edit(edit_paused).await;
        result?;
        Ok(resumed?)
    }

    /// Whether the connection from one area to another is a memory input, or the playback of a twin, and not a mapping
    fn is_memory_input_pair(&self, source: &CorticalIdentifier, destination: &CorticalIdentifier) -> bool {
        self.memory_inputs
            .iter()
            .any(|(input_id, input)| (input_id.source == *source && input_id.memory == *destination) || (input_id.memory == *source && input.twin == Some(*destination)))
    }

    /// Removes one axon bundle from the connectome only
    async fn remove_axon_bundle(&mut self, bundle: EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        match self.request_edit(ConnectomeReshapeStepAxonBundleRemove { bundle }.into()).await? {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::AxonBundleRemove(_)) => Ok(()),
            _ => Err(FeagiRequestResponseError::UnexpectedResponse.into()),
        }
    }

    /// Changes the genome as the connectome removed every axon bundle of the mapping: the mapping, the uses of its connectivity rules,
    /// and the connection noted on both areas if nothing else connects them
    fn forget_mapping(&mut self, pair: &CorticalMappingVoxelToVoxelIdentifier) {
        let Some((mapping, _)) = self.mappings_voxel_to_voxel.remove(pair) else { return };
        for entry in mapping.get_mappings().values() {
            if let Some((_, rule)) = self.connectivity_rules.get_mut(&entry.connectivity_rule_id()) {
                rule.number_uses = rule.number_uses.saturating_sub(1);
            }
        }
        if self.is_connected(&pair.source, &pair.destination) {
            return;
        }
        if let Some((_, context)) = self.cortical_areas.get_mut(&pair.source) {
            context.outgoing_mappings.remove(&pair.destination);
        }
        if let Some((_, context)) = self.cortical_areas.get_mut(&pair.destination) {
            context.incoming_mappings.remove(&pair.source);
        }
    }
}
