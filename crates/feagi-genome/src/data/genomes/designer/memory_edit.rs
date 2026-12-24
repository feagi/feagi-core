//! Editing memory areas while the brain runs

use super::mapping_edit::DeleteMappingError;
use super::modulators::LeftOut;
use super::BoardRuleError;
use super::*;
use crate::basis::cortical_area::processing::interconnect::CSTProcessingInterconnect;
use crate::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::basis::cortical_area::CorticalSubType;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::memory_fire_hashing::replay::MOST_REPLAY_TWINS;
use feagi_connectome::connectome_burst::burst_basis::connectome_editing::{
    ConnectomeEditCheckRemovals, ConnectomeEditQueryMemoryArea, CorticalAreaRemovalRefusal, MemoryAreaReport,
};
use feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::ConnectomeReshapeStepMemoryInputRemove;

/// Why a memory input could not be made. After each except `Connectome` the genome is as it was
#[derive(Debug, thiserror::Error)]
pub(crate) enum CreateMemoryInputError<FIQ: FeagiIndexQuantization> {
    #[error("Cortical area of ID {0} does not exist")]
    CorticalAreaNotFound(CorticalIdentifier),
    #[error(transparent)]
    BoardRule(#[from] BoardRuleError),
    #[error("Cortical area {0} is not a memory area")]
    DestinationNotMemory(CorticalIdentifier),
    #[error("Memory area {0} can't feed itself")]
    OwnSource(CorticalIdentifier),
    #[error("Memory area {0} has as many twins as it can have")]
    TooManyTwins(CorticalIdentifier),
    /// Only an area without voxels, which an Interconnect area never is
    #[error("Cortical area {0} can't have a twin")]
    NoTwinPossible(CorticalIdentifier),
    #[error(transparent)]
    InvalidCorticalID(#[from] CorticalIdentifierParseError),
    #[error("The new ID {0} is taken")]
    CollidingCorticalID(CorticalIdentifier),
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    #[error("The connectome did not add the memory input: {0}")]
    InputRefused(GenomeConnectomeEditError<FIQ>),
    #[error(transparent)]
    Connectome(#[from] GenomeConnectomeEditError<FIQ>),
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Asks the connectome, without pausing it, what a memory area holds. `None` if the area doesn't exist or is not a memory area
    pub(crate) async fn query_memory_area(&mut self, area: &CorticalIdentifier) -> Result<Option<MemoryAreaReport>, GenomeConnectomeEditError<FIQ>> {
        let Some((_, context)) = self.cortical_areas.get(area) else {
            return Ok(None);
        };
        let ConnectomeEditResultantEnum::QueryMemoryArea(answer) = self
            .request_edit(
                ConnectomeEditQueryMemoryArea {
                    area: context.cortical_area_index,
                }
                .into(),
            )
            .await?
        else {
            return Err(FeagiRequestResponseError::UnexpectedResponse.into());
        };
        Ok(answer.0)
    }

    /// Makes the neurons of `source` that fire patterns of the memory area `memory`, while the brain runs. An Interconnect source gets a new
    /// twin, an area that plays back what the memory area saw in it. Every other source is only watched. Gives whether anything was made: a
    /// pair that has the input already is left as it is. Everything known is checked first, and the twin goes again if the connectome
    /// refuses the input. The connectome is paused once for all of it
    pub(crate) async fn create_memory_input(
        &mut self,
        source: CorticalIdentifier,
        memory: CorticalIdentifier,
    ) -> Result<bool, CreateMemoryInputError<FIQ>> {
        let result = self.create_memory_input_edit(source, memory).await;
        self.refresh_ports();
        result
    }

    async fn create_memory_input_edit(
        &mut self,
        source: CorticalIdentifier,
        memory: CorticalIdentifier,
    ) -> Result<bool, CreateMemoryInputError<FIQ>> {
        use CreateMemoryInputError as Error;
        if self.is_engine_damaged {
            return Err(Error::EngineDamaged);
        }
        let (source_area, _) = self.cortical_areas.get(&source).ok_or(Error::CorticalAreaNotFound(source))?;
        let (memory_area, _) = self.cortical_areas.get(&memory).ok_or(Error::CorticalAreaNotFound(memory))?;
        if !CSTProcessingMemory::owns_cortical_identifier(&memory) {
            return Err(Error::DestinationNotMemory(memory));
        }
        if source == memory {
            return Err(Error::OwnSource(memory));
        }
        let input_id = CorticalMappingMemoryInputIdentifier { source, memory };
        if self.memory_inputs.contains_key(&input_id) {
            return Ok(false);
        }
        self.board().check_new_wires(&[(source, memory)])?;
        let twin = match CSTProcessingInterconnect::owns_cortical_identifier(&source) {
            false => None,
            true => {
                if self
                    .memory_inputs
                    .iter()
                    .filter(|(id, input)| id.memory == memory && input.twin.is_some())
                    .count()
                    >= usize::from(MOST_REPLAY_TWINS)
                {
                    return Err(Error::TooManyTwins(memory));
                }
                let area = source_area
                    .new_replay_twin(self.root_brain_region.0.hierarchy.root_id, memory_area.parent_region)
                    .ok_or(Error::NoTwinPossible(source))?;
                let id = CSTProcessingInterconnect::wrap_cortical_identifier_from_data_and_context((), &CorticalIDInnerRNGSTD)?;
                if self.contains_cortical_area_id(&id) {
                    return Err(Error::CollidingCorticalID(id));
                }
                Some((id, area))
            }
        };

        let edit_paused = self.edit_will_pause();
        let result = self.insert_input_with_new_twin(input_id, twin).await;
        let resumed = self.resume_after_edit(edit_paused).await;
        result?;
        resumed?;
        Ok(true)
    }

    /// Adds the twin, then the input. If the connectome refuses the input, the twin goes again
    async fn insert_input_with_new_twin(
        &mut self,
        input_id: CorticalMappingMemoryInputIdentifier,
        twin: Option<(CorticalIdentifier, CorticalAreaContainer<FIQ, NMNeurogenesisGeneratorTag<FIQ>>)>,
    ) -> Result<(), CreateMemoryInputError<FIQ>> {
        use CreateMemoryInputError as Error;
        let twin_id = twin.as_ref().map(|(id, _)| *id);
        if let Some((id, area)) = twin {
            self.insert_cortical_area(id, area).await.map_err(Error::InputRefused)?;
        }
        let Err(refused) = self.insert_memory_input(input_id, CorticalMappingMemoryInput { twin: twin_id }).await else {
            return Ok(());
        };
        if self.is_engine_damaged {
            return Err(Error::EngineDamaged);
        }
        if let Some(id) = twin_id {
            if let Err(error) = self.delete_one_cortical_area(&id).await {
                self.is_engine_damaged = true;
                return Err(Error::Connectome(error));
            }
        }
        Err(Error::InputRefused(refused))
    }

    /// Takes a memory input away while the brain runs, and the twin that plays it back with everything connected to that twin. The memories
    /// stay. Everything is checked first, so a refusal changes nothing. The input must exist. A modulator that watched the twin stays without a
    /// driver, as in `delete_cortical_areas`
    pub(super) async fn remove_memory_input(&mut self, input_id: CorticalMappingMemoryInputIdentifier) -> Result<(), DeleteMappingError<FIQ>> {
        let twin = self.memory_inputs[&input_id].twin;
        if let Some(twin) = twin {
            if self.is_used_by_agent(&twin) {
                return Err(DeleteMappingError::TwinUsedByAgent(twin));
            }
            // Asked of the connectome without pausing it. The twin is free once the input is gone
            let area = self.cortical_areas[&twin].1.cortical_area_index;
            let ConnectomeEditResultantEnum::CheckRemovals(answer) = self.request_edit(ConnectomeEditCheckRemovals { area }.into()).await? else {
                return Err(GenomeConnectomeEditError::from(FeagiRequestResponseError::UnexpectedResponse).into());
            };
            match answer.0 {
                None | Some(CorticalAreaRemovalRefusal::AreaIsTwin) => {}
                Some(
                    CorticalAreaRemovalRefusal::AreaDrivesModulator
                    | CorticalAreaRemovalRefusal::AreaHasModulatorList
                    | CorticalAreaRemovalRefusal::BundleHasMappingList,
                ) if self.has_modulators(LeftOut::Areas(&[twin])) => {}
                Some(_) => return Err(DeleteMappingError::TwinRefusedRemoval(twin)),
            }
        }

        let index_of = |id: &CorticalIdentifier| self.cortical_areas[id].1.cortical_area_index;
        let (source_index, memory_index) = (index_of(&input_id.source), index_of(&input_id.memory));
        let edit_paused = self.edit_will_pause();
        let twins: Vec<CorticalIdentifier> = twin.into_iter().collect();
        let mut result = self.leave_out_modulators(LeftOut::Areas(&twins)).await;
        if result.is_ok() {
            result = self.remove_memory_input_from_connectome(source_index, memory_index).await;
        }
        if result.is_ok() {
            self.memory_inputs.remove(&input_id);
            if !self.is_connected(&input_id.source, &input_id.memory) {
                if let Some((_, context)) = self.cortical_areas.get_mut(&input_id.source) {
                    context.outgoing_mappings.remove(&input_id.memory);
                }
                if let Some((_, context)) = self.cortical_areas.get_mut(&input_id.memory) {
                    context.incoming_mappings.remove(&input_id.source);
                }
            }
            if let Some(twin) = twin {
                result = self.delete_one_cortical_area(&twin).await;
            }
        }
        if result.is_err() {
            let _ = self.restore_modulators().await;
        }
        let resumed = self.resume_after_edit(edit_paused).await;
        result?;
        Ok(resumed?)
    }

    /// Takes a memory input, and the playback of it, from the connectome only
    pub(super) async fn remove_memory_input_from_connectome(
        &mut self,
        source_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        memory_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    ) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        match self
            .request_edit(ConnectomeReshapeStepMemoryInputRemove { source_index, memory_index }.into())
            .await?
        {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::MemoryInputRemove(_)) => Ok(()),
            _ => Err(FeagiRequestResponseError::UnexpectedResponse.into()),
        }
    }
}
