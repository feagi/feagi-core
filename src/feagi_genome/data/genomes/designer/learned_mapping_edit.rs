//! Adding, changing and removing learned mappings while the brain runs

use super::modulators::LeftOut;
use super::BoardRuleError;
use super::*;
use crate::feagi_genome::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::feagi_genome::basis::cortical_area::CorticalSubType;
use crate::feagi_genome::data::containers::modulator::ModulatorListError;
use crate::feagi_genome::data::containers::modulator::acts_on_mappings;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    plastic_generator_parameters, SMV2VPlasticDataAxonBundleProperties, SMV2VPlasticPropertiesError, SMV2VPlasticQuantEnum,
};
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepLearnedMappingRemove, ConnectomeReshapeStepLearnedMappingSettingsReplace,
};

/// Why a learned mapping could not be made or changed. None of these changed anything, except that `Connectome` may be a connectome that
/// failed on the way
#[derive(Debug, thiserror::Error)]
pub(in crate::feagi_genome) enum SetLearnedMappingError<FIQ: FeagiIndexQuantization> {
    #[error("Cortical area of ID {0} does not exist")]
    CorticalAreaNotFound(CorticalIdentifier),
    #[error(transparent)]
    BoardRule(#[from] BoardRuleError),
    #[error("Cortical area {0} is not a memory area, and only memories make connections by themselves")]
    SourceNotMemory(CorticalIdentifier),
    #[error("A connection can't learn with these settings: {0}")]
    Settings(SMV2VPlasticPropertiesError),
    #[error("The modulators are refused: {0}")]
    Modulators(ModulatorListError),
    /// A brain could learn to reward itself
    #[error("Something learns into cortical area {0}, which would give a reward to something that learns")]
    LearningIntoRewardDriver(CorticalIdentifier),
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    #[error(transparent)]
    Connectome(#[from] GenomeConnectomeEditError<FIQ>),
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    pub(in crate::feagi_genome) fn learned_mapping(&self, source: CorticalIdentifier, destination: CorticalIdentifier) -> Option<&CorticalMappingLearnedMapping> {
        self.learned_mappings
            .get(&CorticalMappingLearnedMappingIdentifier { source, destination })
    }

    /// Creates a learned mapping (default limit, `is_associative` set) or updates its settings, keeping links, limit and freeze; equal is a no-op.
    /// Pauses and resumes the connectome.
    pub(in crate::feagi_genome) async fn set_learned_mapping(
        &mut self,
        source: CorticalIdentifier,
        destination: CorticalIdentifier,
        properties: SMV2VPlasticDataAxonBundleProperties,
        delay: SynapticDelay,
        modulators: Vec<ModulatorID>,
    ) -> Result<MappingApplied, SetLearnedMappingError<FIQ>> {
        let result = self.set_learned_mapping_edit(source, destination, properties, delay, modulators).await;
        self.refresh_ports();
        result
    }

    async fn set_learned_mapping_edit(
        &mut self,
        source: CorticalIdentifier,
        destination: CorticalIdentifier,
        mut properties: SMV2VPlasticDataAxonBundleProperties,
        delay: SynapticDelay,
        modulators: Vec<ModulatorID>,
    ) -> Result<MappingApplied, SetLearnedMappingError<FIQ>> {
        use SetLearnedMappingError as Error;
        if self.is_engine_damaged {
            return Err(Error::EngineDamaged);
        }
        let index_of = |id: &CorticalIdentifier| match self.cortical_areas.get(id) {
            Some((_, context)) => Ok(context.cortical_area_index),
            None => Err(Error::CorticalAreaNotFound(*id)),
        };
        let (source_index, destination_index) = (index_of(&source)?, index_of(&destination)?);
        if !CSTProcessingMemory::owns_cortical_identifier(&source) {
            return Err(Error::SourceNotMemory(source));
        }
        properties.rule.is_associative = true;
        plastic_generator_parameters::<SMV2VPlasticFloat32Definition>(properties.clone()).map_err(Error::Settings)?;

        self.check_list(&modulators, acts_on_mappings).map_err(Error::Modulators)?;
        if let Some(area) =
            self.learning_into_reward_driver(Some((CorticalMappingVoxelToVoxelIdentifier { source, destination }, &[&modulators[..]])))
        {
            return Err(Error::LearningIntoRewardDriver(area));
        }
        self.check_lists_fit(usize::from(!modulators.is_empty()))?;
        self.board().check_new_wires(&[(source, destination)])?;

        let pair = CorticalMappingLearnedMappingIdentifier { source, destination };
        let Some(stored) = self.learned_mappings.get(&pair) else {
            let learned = CorticalMappingLearnedMapping {
                properties,
                delay,
                most_links: None,
                modulators,
            };
            let has_modulators = !learned.modulators.is_empty();
            let edit_paused = self.edit_will_pause();
            let mut result = self.insert_learned_mapping(pair, learned).await;
            if result.is_ok() && has_modulators {
                result = self.send_modulators().await;
                if result.is_err() {
                    // Refused as a whole, so the engine only holds the new mapping, without its list. It goes again
                    match self.remove_learned_mapping_from_connectome(source_index, destination_index).await {
                        Ok(()) => {
                            self.learned_mappings.remove(&pair);
                            self.forget_connection(&source, &destination);
                        }
                        Err(_) => self.is_engine_damaged = true,
                    }
                }
            }
            let resumed = self.resume_after_edit(edit_paused).await;
            result?;
            resumed?;
            return Ok(MappingApplied::Rebuilt);
        };
        let has_new_settings = stored.properties != properties || stored.delay != delay;
        let has_new_modulators = stored.modulators != modulators;
        if !has_new_settings && !has_new_modulators {
            return Ok(MappingApplied::InPlace);
        }
        let step = ConnectomeReshapeStepLearnedMappingSettingsReplace {
            source_index,
            destination_index,
            properties: SMV2VPlasticQuantEnum::Float32(properties.clone()),
            delay,
        };
        let modulators_before = stored.modulators.clone();
        let edit_paused = self.edit_will_pause();
        let mut result = Ok(());
        // The modulators first: a refused list is refused as a whole, so only the genome has to go back
        if has_new_modulators {
            self.set_learned_modulators(&pair, modulators);
            result = self.send_modulators().await;
            if result.is_err() {
                self.set_learned_modulators(&pair, modulators_before.clone());
            }
        }
        if result.is_ok() && has_new_settings {
            result = match self.request_edit(step.into()).await {
                Ok(ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::LearnedMappingSettingsReplace(_))) => Ok(()),
                Ok(_) => Err(GenomeConnectomeEditError::from(FeagiRequestResponseError::UnexpectedResponse)),
                Err(error) => Err(error),
            };
            match &result {
                Ok(()) => {
                    if let Some(stored) = self.learned_mappings.get_mut(&pair) {
                        stored.properties = properties;
                        stored.delay = delay;
                    }
                }
                Err(_) if has_new_modulators => {
                    self.set_learned_modulators(&pair, modulators_before);
                    result = self.restore_modulators().await.and(result);
                }
                Err(_) => {}
            }
        }
        let resumed = self.resume_after_edit(edit_paused).await;
        result?;
        resumed?;
        Ok(MappingApplied::InPlace)
    }

    fn set_learned_modulators(&mut self, pair: &CorticalMappingLearnedMappingIdentifier, modulators: Vec<ModulatorID>) {
        if let Some(stored) = self.learned_mappings.get_mut(pair) {
            stored.modulators = modulators;
        }
    }

    /// Removes a learned mapping with every link it made. A pair without one is left as it is. The connectome is paused for the edit, and
    /// resumed at the end
    pub(in crate::feagi_genome) async fn remove_learned_mapping(
        &mut self,
        source: CorticalIdentifier,
        destination: CorticalIdentifier,
    ) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        let result = self.remove_learned_mapping_edit(source, destination).await;
        self.refresh_ports();
        result
    }

    async fn remove_learned_mapping_edit(
        &mut self,
        source: CorticalIdentifier,
        destination: CorticalIdentifier,
    ) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        let pair = CorticalMappingLearnedMappingIdentifier { source, destination };
        if !self.learned_mappings.contains_key(&pair) {
            return Ok(());
        }
        let index_of = |id: &CorticalIdentifier| self.cortical_areas[id].1.cortical_area_index;
        let (source_index, destination_index) = (index_of(&source), index_of(&destination));
        let edit_paused = self.edit_will_pause();
        let result = match self
            .leave_out_modulators(LeftOut::Mappings(&[CorticalMappingVoxelToVoxelIdentifier { source, destination }]))
            .await
        {
            Err(error) => Err(error),
            Ok(()) => self.remove_learned_mapping_from_connectome(source_index, destination_index).await,
        };
        if result.is_ok() {
            self.learned_mappings.remove(&pair);
            self.forget_connection(&source, &destination);
        } else {
            let _ = self.restore_modulators().await;
        }
        let resumed = self.resume_after_edit(edit_paused).await;
        result?;
        resumed
    }

    /// Takes a learned mapping, with its links, from the connectome only
    pub(super) async fn remove_learned_mapping_from_connectome(
        &mut self,
        source_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
        destination_index: EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>,
    ) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        match self
            .request_edit(
                ConnectomeReshapeStepLearnedMappingRemove {
                    source_index,
                    destination_index,
                }
                .into(),
            )
            .await?
        {
            ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::LearnedMappingRemove(_)) => Ok(()),
            _ => Err(FeagiRequestResponseError::UnexpectedResponse.into()),
        }
    }
}
