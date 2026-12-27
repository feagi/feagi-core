//! Stopping and starting what learns while the brain runs, and giving learned weights back their start

use super::*;
use crate::feagi_genome::basis::cortical_area::processing::memory::CSTProcessingMemory;
use crate::feagi_genome::basis::cortical_area::CorticalSubType;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::container::CorticalMappingEntryContainer;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::quantization::quantizable::QuantizedDecimalTrait;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticQuantEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::VoxelToVoxelSynaptogenesisGenerator;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::{
    ConnectomeEditLearningSwitch, ConnectomeEditResetWeights, ConnectomeEditResultantResetWeights, LearningTarget, WeightsTarget,
};
use std::collections::HashSet;

/// Why learning could not be switched, or weights not be reset
#[derive(Debug, thiserror::Error)]
pub(in crate::feagi_genome) enum LearningEditError<FIQ: FeagiIndexQuantization> {
    #[error("Cortical area of ID {0} does not exist")]
    CorticalAreaNotFound(CorticalIdentifier),
    #[error("Cortical area {0} is not a memory area")]
    NotMemoryArea(CorticalIdentifier),
    #[error("There is no mapping from {from} to {to}")]
    MappingNotFound { from: CorticalIdentifier, to: CorticalIdentifier },
    /// Its weights never change, or it is a memory input, which has none
    #[error("The mapping from {from} to {to} does not learn")]
    MappingDoesNotLearn { from: CorticalIdentifier, to: CorticalIdentifier },
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    #[error(transparent)]
    Connectome(#[from] GenomeConnectomeEditError<FIQ>),
}

/// The weights of a mapping that were given back their start
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::feagi_genome) struct WeightsReset {
    pub(in crate::feagi_genome) synapses: u64,
    /// The weight they have now. With several rules, that of the first that learns. That of the synapses if none learns
    pub(in crate::feagi_genome) weight: f32,
}

/// The weights into an area that were given back their start
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::feagi_genome) struct IncomingWeightsReset {
    /// Mappings into the area that learn
    pub(in crate::feagi_genome) mappings: u32,
    pub(in crate::feagi_genome) synapses: u64,
}

/// Everything whose learning is stopped, in the order of the IDs
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::feagi_genome) struct FrozenLearning {
    pub(in crate::feagi_genome) memory_areas: Vec<CorticalIdentifier>,
    pub(in crate::feagi_genome) mappings: Vec<(CorticalIdentifier, CorticalIdentifier)>,
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    //region The switches

    /// Stops or starts the learning of a memory area: its memories, and every learned mapping at either end of it
    pub(in crate::feagi_genome) async fn set_memory_area_frozen(&mut self, area: CorticalIdentifier, is_frozen: bool) -> Result<(), LearningEditError<FIQ>> {
        use LearningEditError as Error;
        if self.is_engine_damaged {
            return Err(Error::EngineDamaged);
        }
        let (_, context) = self.cortical_areas.get(&area).ok_or(Error::CorticalAreaNotFound(area))?;
        if !CSTProcessingMemory::owns_cortical_identifier(&area) {
            return Err(Error::NotMemoryArea(area));
        }
        let target = LearningTarget::MemoryArea(context.cortical_area_index);
        let edit_paused = self.edit_will_pause();
        let switched = self.request_edit(ConnectomeEditLearningSwitch { target, is_frozen }.into()).await;
        let resumed = self.resume_after_edit(edit_paused).await;
        switched?;
        Ok(resumed?)
    }

    /// Stops or starts the learning of every rule of a mapping that learns, and notes it in the genome. A learned mapping is only switched in
    /// the connectome, as the genome has no place for it
    pub(in crate::feagi_genome) async fn set_mapping_frozen(
        &mut self,
        source: CorticalIdentifier,
        destination: CorticalIdentifier,
        is_frozen: bool,
    ) -> Result<(), LearningEditError<FIQ>> {
        use LearningEditError as Error;
        if self.is_engine_damaged {
            return Err(Error::EngineDamaged);
        }
        self.check_mapping_exists(source, destination)?;
        let targets = self.weights_of_mapping(source, destination);
        if targets.is_empty() {
            return Err(Error::MappingDoesNotLearn {
                from: source,
                to: destination,
            });
        }
        let edit_paused = self.edit_will_pause();
        let mut switched = Ok(());
        for target in targets {
            let (target, bundle) = match target {
                WeightsTarget::AxonBundle(bundle) => (LearningTarget::AxonBundle(bundle), Some(bundle)),
                WeightsTarget::LearnedMapping { source, destination } => (LearningTarget::LearnedMapping { source, destination }, None),
            };
            if let Err(error) = self.request_edit(ConnectomeEditLearningSwitch { target, is_frozen }.into()).await {
                switched = Err(error);
                break;
            }
            // Noted one by one, so that the genome says what the connectome has if a later one fails
            if let Some(bundle) = bundle {
                self.note_bundle_frozen(source, destination, bundle, is_frozen);
            }
        }
        let resumed = self.resume_after_edit(edit_paused).await;
        switched?;
        Ok(resumed?)
    }

    /// If the learning of a mapping is stopped, which is when that of every rule of it that learns is. None if there is no mapping. The switch
    /// of a memory area at an end of it is not looked at
    pub(in crate::feagi_genome) async fn is_mapping_frozen(
        &mut self,
        source: CorticalIdentifier,
        destination: CorticalIdentifier,
    ) -> Result<Option<bool>, GenomeConnectomeEditError<FIQ>> {
        if !self.is_connected(&source, &destination) {
            return Ok(None);
        }
        let of_bundles = self.are_bundles_frozen(&CorticalMappingVoxelToVoxelIdentifier { source, destination });
        if !self
            .learned_mappings
            .contains_key(&CorticalMappingLearnedMappingIdentifier { source, destination })
        {
            return Ok(Some(of_bundles == Some(true)));
        }
        let of_links = self
            .query_learned_mapping(source, destination)
            .await?
            .is_some_and(|report| report.is_learning_frozen);
        Ok(Some(of_links && of_bundles != Some(false)))
    }

    /// Every memory area and mapping whose learning is stopped
    pub(in crate::feagi_genome) async fn frozen_learning(&mut self) -> Result<FrozenLearning, GenomeConnectomeEditError<FIQ>> {
        let mut frozen = FrozenLearning::default();
        let mut areas: Vec<CorticalIdentifier> = self
            .cortical_areas
            .keys()
            .filter(|id| CSTProcessingMemory::owns_cortical_identifier(id))
            .copied()
            .collect();
        areas.sort_by_key(|id| id.to_string());
        for area in areas {
            if self.query_memory_area(&area).await?.is_some_and(|report| report.is_learning_frozen) {
                frozen.memory_areas.push(area);
            }
        }
        let of_voxels = self.mappings_voxel_to_voxel.keys().map(|pair| (pair.source, pair.destination));
        let of_links = self.learned_mappings.keys().map(|pair| (pair.source, pair.destination));
        let mut pairs: Vec<(CorticalIdentifier, CorticalIdentifier)> = of_voxels.chain(of_links).collect::<HashSet<_>>().into_iter().collect();
        pairs.sort_by_key(|(source, destination)| (source.to_string(), destination.to_string()));
        for (source, destination) in pairs {
            if self.is_mapping_frozen(source, destination).await? == Some(true) {
                frozen.mappings.push((source, destination));
            }
        }
        Ok(frozen)
    }

    /// If every axon bundle of the mapping that learns is frozen, by the genome. None if none learns
    pub(super) fn are_bundles_frozen(&self, pair: &CorticalMappingVoxelToVoxelIdentifier) -> Option<bool> {
        let (mapping, _) = self.mappings_voxel_to_voxel.get(pair)?;
        mapping
            .get_mappings()
            .values()
            .filter_map(|entry| match entry.synapse_model_parameters() {
                SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(generator)) => Some(generator.axon_bundle_internal().is_frozen),
                SMV2VData::Multiplier(_) => None,
            })
            .reduce(|all, is_frozen| all && is_frozen)
    }

    fn note_bundle_frozen(
        &mut self,
        source: CorticalIdentifier,
        destination: CorticalIdentifier,
        bundle: EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>,
        is_frozen: bool,
    ) {
        let Some((mapping, context)) = self
            .mappings_voxel_to_voxel
            .get_mut(&CorticalMappingVoxelToVoxelIdentifier { source, destination })
        else {
            return;
        };
        let Some(id) = context
            .axon_bundle_indexes
            .iter()
            .find(|(_, of_entry)| **of_entry == bundle)
            .map(|(id, _)| *id)
        else {
            return;
        };
        let Some(entry) = mapping.get_mappings_mut().get_mut(&id) else { return };
        let SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(generator)) = entry.synapse_model_parameters() else {
            return;
        };
        let mut parameters = generator.copy_parameters();
        parameters.axon_bundle_internal.is_frozen = is_frozen;
        let generator = VoxelToVoxelSynaptogenesisGenerator::new(generator.connectivity_rule().clone(), parameters);
        *entry = CorticalMappingEntryContainer::new(
            entry.connectivity_rule_id(),
            SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(generator)),
            entry.delay(),
            entry.modulators().to_vec(),
        );
    }

    //endregion

    //region The weights

    /// Gives every synapse of a mapping that learned the weight it was made with, and every link that of a new one. A mapping whose weights
    /// never change has nothing to reset, and is answered with its weight
    pub(in crate::feagi_genome) async fn reset_mapping_weights(
        &mut self,
        source: CorticalIdentifier,
        destination: CorticalIdentifier,
    ) -> Result<WeightsReset, LearningEditError<FIQ>> {
        use LearningEditError as Error;
        if self.is_engine_damaged {
            return Err(Error::EngineDamaged);
        }
        self.check_mapping_exists(source, destination)?;
        let targets = self.weights_of_mapping(source, destination);
        if targets.is_empty() {
            let weight = self.fixed_weight(source, destination).ok_or(Error::MappingDoesNotLearn {
                from: source,
                to: destination,
            })?;
            return Ok(WeightsReset { synapses: 0, weight });
        }
        let edit_paused = self.edit_will_pause();
        let reset = self.reset_weights_of(&targets).await;
        let resumed = self.resume_after_edit(edit_paused).await;
        let reset = reset?;
        resumed?;
        Ok(reset)
    }

    /// [`Self::reset_mapping_weights`] for every mapping into each of the areas, in one pause. All areas are checked first
    pub(in crate::feagi_genome) async fn reset_incoming_weights(&mut self, areas: &[CorticalIdentifier]) -> Result<Vec<IncomingWeightsReset>, LearningEditError<FIQ>> {
        use LearningEditError as Error;
        if self.is_engine_damaged {
            return Err(Error::EngineDamaged);
        }
        let mut targets_of_areas = Vec::with_capacity(areas.len());
        for area in areas {
            let (_, context) = self.cortical_areas.get(area).ok_or(Error::CorticalAreaNotFound(*area))?;
            let of_mappings: Vec<_> = context
                .incoming_mappings
                .iter()
                .map(|source| self.weights_of_mapping(*source, *area))
                .filter(|targets| !targets.is_empty())
                .collect();
            targets_of_areas.push(of_mappings);
        }
        let mut resets = vec![IncomingWeightsReset::default(); areas.len()];
        if targets_of_areas.iter().all(Vec::is_empty) {
            return Ok(resets);
        }
        let edit_paused = self.edit_will_pause();
        let mut result = Ok(());
        'areas: for (reset, of_mappings) in resets.iter_mut().zip(targets_of_areas) {
            for targets in of_mappings {
                match self.reset_weights_of(&targets).await {
                    Ok(of_mapping) => {
                        reset.mappings += 1;
                        reset.synapses += of_mapping.synapses;
                    }
                    Err(error) => {
                        result = Err(error);
                        break 'areas;
                    }
                }
            }
        }
        let resumed = self.resume_after_edit(edit_paused).await;
        result?;
        resumed?;
        Ok(resets)
    }

    /// Needs at least one target. Does not resume the connectome
    async fn reset_weights_of(&mut self, targets: &[WeightsTarget<FIQ>]) -> Result<WeightsReset, GenomeConnectomeEditError<FIQ>> {
        let mut reset: Option<WeightsReset> = None;
        for target in targets {
            let ConnectomeEditResultantEnum::ResetWeights(ConnectomeEditResultantResetWeights { synapses, weight }) =
                self.request_edit(ConnectomeEditResetWeights { target: *target }.into()).await?
            else {
                return Err(FeagiRequestResponseError::UnexpectedResponse.into());
            };
            let all = reset.get_or_insert(WeightsReset { synapses: 0, weight });
            all.synapses += synapses;
        }
        reset.ok_or_else(|| FeagiRequestResponseError::UnexpectedResponse.into())
    }

    /// What has weights that can change in a mapping: its axon bundles that learn, in the order they were added, then its learned links
    fn weights_of_mapping(&self, source: CorticalIdentifier, destination: CorticalIdentifier) -> Vec<WeightsTarget<FIQ>> {
        let mut bundles: Vec<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>> = Vec::new();
        if let Some((mapping, context)) = self
            .mappings_voxel_to_voxel
            .get(&CorticalMappingVoxelToVoxelIdentifier { source, destination })
        {
            let learns = mapping
                .get_mappings()
                .iter()
                .filter(|(_, entry)| matches!(entry.synapse_model_parameters(), SMV2VData::Plastic(_)));
            bundles.extend(learns.filter_map(|(id, _)| context.axon_bundle_indexes.get(id)));
        }
        bundles.sort_by_key(|bundle| bundle.quant_to_usize());
        let mut targets: Vec<WeightsTarget<FIQ>> = bundles.into_iter().map(WeightsTarget::AxonBundle).collect();
        if self
            .learned_mappings
            .contains_key(&CorticalMappingLearnedMappingIdentifier { source, destination })
        {
            if let (Some((_, from)), Some((_, to))) = (self.cortical_areas.get(&source), self.cortical_areas.get(&destination)) {
                targets.push(WeightsTarget::LearnedMapping {
                    source: from.cortical_area_index,
                    destination: to.cortical_area_index,
                });
            }
        }
        targets
    }

    /// The weight of the synapses of a mapping that does not learn, by its first rule. None if it has no synapses, as a memory input
    fn fixed_weight(&self, source: CorticalIdentifier, destination: CorticalIdentifier) -> Option<f32> {
        let (mapping, context) = self
            .mappings_voxel_to_voxel
            .get(&CorticalMappingVoxelToVoxelIdentifier { source, destination })?;
        mapping
            .get_mappings()
            .iter()
            .filter_map(|(id, entry)| match entry.synapse_model_parameters() {
                SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator)) => Some((
                    context.axon_bundle_indexes.get(id)?.quant_to_usize(),
                    generator.axon_bundle_properties().multiplier.quant_to_f32(),
                )),
                SMV2VData::Plastic(_) => None,
            })
            .min_by_key(|(bundle, _)| *bundle)
            .map(|(_, weight)| weight)
    }

    //endregion

    fn check_mapping_exists(&self, source: CorticalIdentifier, destination: CorticalIdentifier) -> Result<(), LearningEditError<FIQ>> {
        for id in [source, destination] {
            if !self.cortical_areas.contains_key(&id) {
                return Err(LearningEditError::CorticalAreaNotFound(id));
            }
        }
        match self.is_connected(&source, &destination) {
            true => Ok(()),
            false => Err(LearningEditError::MappingNotFound {
                from: source,
                to: destination,
            }),
        }
    }
}
