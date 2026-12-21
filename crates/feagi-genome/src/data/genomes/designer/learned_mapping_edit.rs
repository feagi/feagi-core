//! Adding, changing and removing learned mappings while the brain runs

use super::*;
use crate::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::basis::cortical_area::CorticalSubType;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    plastic_generator_parameters, SMV2VPlasticDataAxonBundleProperties, SMV2VPlasticPropertiesError,
};
use feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepLearnedMappingRemove, ConnectomeReshapeStepLearnedMappingSettingsReplace,
};

/// Why a learned mapping could not be made or changed. None of these changed anything, except that `Connectome` may be a connectome that
/// failed on the way
#[derive(Debug, thiserror::Error)]
pub(crate) enum SetLearnedMappingError<FIQ: FeagiIndexQuantization> {
    #[error("Cortical area of ID {0} does not exist")]
    CorticalAreaNotFound(CorticalIdentifier),
    #[error("Cortical area {0} is not a memory area, and only memories make connections by themselves")]
    SourceNotMemory(CorticalIdentifier),
    #[error("A connection can't learn with these settings: {0}")]
    Settings(SMV2VPlasticPropertiesError),
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    #[error(transparent)]
    Connectome(#[from] GenomeConnectomeEditError<FIQ>),
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    pub(crate) fn learned_mapping(&self, source: CorticalIdentifier, destination: CorticalIdentifier) -> Option<&CorticalMappingLearnedMapping> {
        self.learned_mappings
            .get(&CorticalMappingLearnedMappingIdentifier { source, destination })
    }

    /// Makes a learned mapping between two areas, without links and with the default limit. If there is one, it is given these settings where
    /// it stands: its links, its limit and whether its learning is stopped stay. Equal settings send nothing. `is_associative` is set here.
    /// The connectome is paused for the edit, and resumed at the end
    pub(crate) async fn set_learned_mapping(
        &mut self,
        source: CorticalIdentifier,
        destination: CorticalIdentifier,
        mut properties: SMV2VPlasticDataAxonBundleProperties,
        delay: SynapticDelay,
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

        let pair = CorticalMappingLearnedMappingIdentifier { source, destination };
        let Some(stored) = self.learned_mappings.get(&pair) else {
            let learned = CorticalMappingLearnedMapping {
                properties,
                delay,
                most_links: None,
                modulators: Vec::new(),
            };
            let edit_paused = self.edit_will_pause();
            let result = self.insert_learned_mapping(pair, learned).await;
            let resumed = self.resume_after_edit(edit_paused).await;
            result?;
            resumed?;
            return Ok(MappingApplied::Rebuilt);
        };
        if stored.properties == properties && stored.delay == delay {
            return Ok(MappingApplied::InPlace);
        }
        let step = ConnectomeReshapeStepLearnedMappingSettingsReplace {
            source_index,
            destination_index,
            properties: properties.clone(),
            delay,
        };
        let edit_paused = self.edit_will_pause();
        let result = match self.request_edit(step.into()).await {
            Ok(ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::LearnedMappingSettingsReplace(_))) => Ok(()),
            Ok(_) => Err(GenomeConnectomeEditError::from(FeagiRequestResponseError::UnexpectedResponse)),
            Err(error) => Err(error),
        };
        if result.is_ok() {
            if let Some(stored) = self.learned_mappings.get_mut(&pair) {
                stored.properties = properties;
                stored.delay = delay;
            }
        }
        let resumed = self.resume_after_edit(edit_paused).await;
        result?;
        resumed?;
        Ok(MappingApplied::InPlace)
    }

    /// Removes a learned mapping with every link it made. A pair without one is left as it is. The connectome is paused for the edit, and
    /// resumed at the end
    pub(crate) async fn remove_learned_mapping(
        &mut self,
        source: CorticalIdentifier,
        destination: CorticalIdentifier,
    ) -> Result<(), GenomeConnectomeEditError<FIQ>> {
        let pair = CorticalMappingLearnedMappingIdentifier { source, destination };
        if !self.learned_mappings.contains_key(&pair) {
            return Ok(());
        }
        let index_of = |id: &CorticalIdentifier| self.cortical_areas[id].1.cortical_area_index;
        let step = ConnectomeReshapeStepLearnedMappingRemove {
            source_index: index_of(&source),
            destination_index: index_of(&destination),
        };
        let edit_paused = self.edit_will_pause();
        let result = match self.request_edit(step.into()).await {
            Ok(ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::LearnedMappingRemove(_))) => Ok(()),
            Ok(_) => Err(GenomeConnectomeEditError::from(FeagiRequestResponseError::UnexpectedResponse)),
            Err(error) => Err(error),
        };
        if result.is_ok() {
            self.learned_mappings.remove(&pair);
            self.forget_connection(&source, &destination);
        }
        let resumed = self.resume_after_edit(edit_paused).await;
        result?;
        resumed
    }
}
