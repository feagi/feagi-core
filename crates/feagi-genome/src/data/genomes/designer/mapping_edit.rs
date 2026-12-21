//! Editing the mappings between cortical areas in the genome and the connectome together

use super::{CorticalMappingDesignerContext, GenomeConnectomeEditError, GenomeDesigner};
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::ConnectivityRuleIdentifier;
use crate::basis::cortical_mapping::voxel_to_voxel::container::{CorticalMappingEntryContainer, CorticalMappingVoxelToVoxelContainer};
use crate::basis::cortical_mapping::voxel_to_voxel::{CorticalMappingVoxelToVoxelIdentifier, MappingEntryID};
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::neuron_layout::CorticalLayoutContextEnum;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapperInitError;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::{SMV2VMultiplierDataAxonBundleProperties, SMV2VMultiplierQuantEnum, V2VMultiplier};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticQuantEnum;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::{SMVoxelToVoxelSynaptogenesisGeneratorTag, SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::{VoxelToVoxelSynaptogenesisGenerator, VoxelToVoxelSynaptogenesisGeneratorParameters};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use std::collections::HashMap;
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
        if !self.bundles_can_be_removed(&bundles).await? {
            return Err(DeleteMappingError::EngineRefusedRemoval { from: source, to: destination });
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

    /// Asks the connectome, without pausing it, whether it removes every one of the axon bundles
    async fn bundles_can_be_removed(&mut self, bundles: &[EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>]) -> Result<bool, GenomeConnectomeEditError<FIQ>> {
        for bundle in bundles {
            let refusal = match self.request_edit(ConnectomeEditCheckAxonBundleRemoval { bundle: *bundle }.into()).await? {
                ConnectomeEditResultantEnum::CheckAxonBundleRemoval(answer) => answer.0,
                _ => return Err(FeagiRequestResponseError::UnexpectedResponse.into()),
            };
            if refusal.is_some() {
                return Ok(false);
            }
        }
        Ok(true)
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

//region Replacing a mapping

/// The entries of a new mapping that the connectome holds: the connectivity rule, the axon bundle, and what the genome keeps
type AddedEntries<FIQ> = Vec<(NewMappingRule, EngineAxonBundleIndex<<FIQ as FeagiIndexQuantization>::AxonBundleIndexCountQuant>, SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>)>;

/// One rule of the mapping that replaces another: which connectivity rule, the multiplier of what passes, and after how many bursts it
/// arrives. Nothing else of a rule is held by the genome yet
#[derive(Clone, Copy, Debug)]
pub(crate) struct NewMappingRule {
    pub rule: ConnectivityRuleIdentifier,
    pub multiplier: f32,
    pub delay: SynapticDelay,
}

/// Why a mapping could not be replaced. Each, except `AddRefused`, `Connectome` and `EngineDamaged`, is found before anything is changed.
/// After `AddRefused` the old mapping is untouched too
#[derive(Debug, thiserror::Error)]
pub(crate) enum ReplaceMappingError<FIQ: FeagiIndexQuantization> {
    #[error("Cortical area of ID {0} does not exist")]
    CorticalAreaNotFound(CorticalIdentifier),
    /// A memory input holds no synapses, and the connectome has no step yet that takes one away
    #[error("The connection from {from} to {to} is a memory input, and memory inputs can't be edited yet")]
    MemoryInputNotEditable { from: CorticalIdentifier, to: CorticalIdentifier },
    #[error("Cortical area {0} has no voxels to connect, as it is a memory area")]
    NotVoxelArea(CorticalIdentifier),
    #[error("The connectivity rule {0:?} is not in this genome")]
    UnknownRule(ConnectivityRuleIdentifier),
    #[error("The connectivity rule {0:?} can't be made for the layouts of these two areas")]
    RuleCannotSpawnMapper(ConnectivityRuleIdentifier),
    #[error("The connectivity rule {0:?} would make more synapses than the connectome can index")]
    TooManySynapses(ConnectivityRuleIdentifier),
    #[error("A multiplier is not a finite number")]
    MultiplierNotFinite,
    /// Rebuilding the synapses of a connection that learns would lose what it learned
    #[error("The connection from {from} to {to} learns, and replacing it would lose its learned weights")]
    StoredConnectionLearns { from: CorticalIdentifier, to: CorticalIdentifier },
    #[error("The connectome refuses to remove an axon bundle of the mapping from {from} to {to}")]
    EngineRefusedRemoval { from: CorticalIdentifier, to: CorticalIdentifier },
    #[error("The connectome can't be edited any more, as an earlier edit left it in an unknown state")]
    EngineDamaged,
    /// The connectome refused to add a new axon bundle (memory limit, too many synapses, indexes). The old mapping is as it was
    #[error("The connectome refused to add an axon bundle: {0}. While the new synapses are made, the old ones are still held")]
    AddRefused(GenomeConnectomeEditError<FIQ>),
    /// The connectome failed after the new axon bundles were added, and before the old ones were removed
    #[error(transparent)]
    Connectome(GenomeConnectomeEditError<FIQ>),
}

impl<FIQ: FeagiIndexQuantization> From<GenomeConnectomeEditError<FIQ>> for ReplaceMappingError<FIQ> {
    fn from(error: GenomeConnectomeEditError<FIQ>) -> Self {
        match error {
            GenomeConnectomeEditError::EngineDamaged => Self::EngineDamaged,
            other => Self::Connectome(other),
        }
    }
}

impl<FIQ: FeagiIndexQuantization> From<DeleteMappingError<FIQ>> for ReplaceMappingError<FIQ> {
    fn from(error: DeleteMappingError<FIQ>) -> Self {
        match error {
            DeleteMappingError::CorticalAreaNotFound(id) => Self::CorticalAreaNotFound(id),
            DeleteMappingError::MemoryInputNotEditable { from, to } => Self::MemoryInputNotEditable { from, to },
            DeleteMappingError::EngineRefusedRemoval { from, to } => Self::EngineRefusedRemoval { from, to },
            DeleteMappingError::EngineDamaged => Self::EngineDamaged,
            DeleteMappingError::Connectome(error) => Self::Connectome(error),
        }
    }
}

/// A rule of a stored entry as the request gives it, or None if the entry learns
fn stored_rule<FIQ: FeagiIndexQuantization>(entry: &CorticalMappingEntryContainer<FIQ, SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>) -> Option<NewMappingRule> {
    match entry.synapse_model_parameters() {
        SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator)) => {
            use feagi_basis::quantization::quantizable::QuantizedDecimalTrait;
            Some(NewMappingRule {
                rule: entry.connectivity_rule_id(),
                multiplier: generator.axon_bundle_properties().multiplier.quant_to_f32(),
                delay: entry.delay(),
            })
        }
        SMV2VData::Plastic(_) => None,
    }
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// How many synapses the mapping from one area to another has. 0 if they have none
    pub(crate) fn mapping_synapse_count(&self, source: CorticalIdentifier, destination: CorticalIdentifier) -> u64 {
        let Some((mapping, _)) = self.mappings_voxel_to_voxel.get(&CorticalMappingVoxelToVoxelIdentifier { source, destination }) else { return 0 };
        mapping
            .get_mappings()
            .values()
            .map(|entry| match entry.synapse_model_parameters() {
                SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator)) => generator.connectivity_rule().number_of_neuron_pairs().quant_to_usize(),
                SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(generator)) => generator.connectivity_rule().number_of_neuron_pairs().quant_to_usize(),
            } as u64)
            .sum()
    }

    /// The layout of the voxels of an area. None if it has none, or does not exist
    fn voxel_layout_of(&self, id: &CorticalIdentifier) -> Option<NeuronLayoutVoxel<FIQ>> {
        match self.cortical_areas.get(id)?.0.neurogenesis.get_layout_cortical_context::<FIQ>() {
            CorticalLayoutContextEnum::Voxel(dimensions) => Some(NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(dimensions)),
            CorticalLayoutContextEnum::Linear(_) => None,
        }
    }

    /// Replaces the rules of the mapping from one area to another with new ones: one axon bundle per rule, made fresh, so what was learned in
    /// the pair is lost (the pair has no learning, which is refused). Everything known is checked first, and rules equal to the stored ones
    /// change nothing and send nothing. Otherwise the new axon bundles are added first, and the old ones removed after, so that a refused
    /// add leaves the old mapping as it was. No rules removes the mapping. The connectome is paused for the edit, and resumed at the end
    pub(crate) async fn replace_mapping(
        &mut self,
        source: CorticalIdentifier,
        destination: CorticalIdentifier,
        rules: &[NewMappingRule],
    ) -> Result<(), ReplaceMappingError<FIQ>> {
        use ReplaceMappingError as Error;
        if rules.is_empty() {
            return Ok(self.delete_mapping(source, destination).await?);
        }
        if self.is_engine_damaged {
            return Err(Error::EngineDamaged);
        }
        for id in [&source, &destination] {
            if !self.cortical_areas.contains_key(id) {
                return Err(Error::CorticalAreaNotFound(*id));
            }
        }
        if self.is_memory_input_pair(&source, &destination) {
            return Err(Error::MemoryInputNotEditable { from: source, to: destination });
        }
        let source_layout = self.voxel_layout_of(&source).ok_or(Error::NotVoxelArea(source))?;
        let destination_layout = self.voxel_layout_of(&destination).ok_or(Error::NotVoxelArea(destination))?;

        // Every rule, made for the two layouts
        let mut prepared: Vec<(NewMappingRule, SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>)> = Vec::new();
        for new in rules {
            if !new.multiplier.is_finite() {
                return Err(Error::MultiplierNotFinite);
            }
            let (rule, _) = self.connectivity_rules.get(&new.rule).ok_or(Error::UnknownRule(new.rule))?;
            let mapper = rule.spawn_mapper(source_layout.clone(), destination_layout.clone()).map_err(|error| match error {
                ConnectivityRuleMapperInitError::TooManySynapses => Error::TooManySynapses(new.rule),
                _ => Error::RuleCannotSpawnMapper(new.rule),
            })?;
            let generator = VoxelToVoxelSynaptogenesisGenerator::<FIQ, SMV2VMultiplierFloat32Definition>::new(
                mapper,
                VoxelToVoxelSynaptogenesisGeneratorParameters {
                    axon_bundle_properties: SMV2VMultiplierDataAxonBundleProperties { multiplier: V2VMultiplier::new(new.multiplier) },
                    axon_bundle_internal: (),
                    axon_bundle_scratch: (),
                    axon_bundle_variance: (),
                },
            );
            prepared.push((*new, SMV2VMultiplierQuantEnum::Float32(generator.into_storage_or_generator_enum()).into()));
        }

        let pair = CorticalMappingVoxelToVoxelIdentifier { source, destination };
        let mut old_bundles: Vec<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>> = Vec::new();
        if let Some((mapping, context)) = self.mappings_voxel_to_voxel.get(&pair) {
            // The same conversion for what is stored and what is asked
            let mut stored = Vec::new();
            for entry in mapping.get_mappings().values() {
                let Some(rule) = stored_rule(entry) else {
                    return Err(Error::StoredConnectionLearns { from: source, to: destination });
                };
                stored.push(rule);
            }
            if stored.len() == rules.len() {
                let mut unmatched = stored;
                let all_found = rules.iter().all(|new| match unmatched.iter().position(|old| old.rule == new.rule && old.multiplier == new.multiplier && old.delay == new.delay) {
                    Some(position) => {
                        unmatched.swap_remove(position);
                        true
                    }
                    None => false,
                });
                if all_found {
                    return Ok(());
                }
            }
            old_bundles = context.axon_bundle_indexes.values().copied().collect();
            old_bundles.sort_by_key(|bundle| bundle.quant_to_usize());
        }

        if !self.bundles_can_be_removed(&old_bundles).await? {
            return Err(Error::EngineRefusedRemoval { from: source, to: destination });
        }

        let source_index = self.cortical_areas[&source].1.cortical_area_index;
        let destination_index = self.cortical_areas[&destination].1.cortical_area_index;
        let edit_paused = self.edit_will_pause();

        // Add first. The old synapses stay until every new bundle is in
        let mut added: AddedEntries<FIQ> = Vec::new();
        let mut refused = None;
        for (rule, data) in prepared {
            let for_genome = data.copy_as_generator();
            match self.add_mapping_entry_to_connectome(source_index, destination_index, data, rule.delay).await {
                Ok(bundle) => added.push((rule, bundle, for_genome)),
                Err(error) => {
                    refused = Some(error);
                    break;
                }
            }
        }
        if let Some(error) = refused {
            // The old mapping stays. The ones just added go
            let mut undone: Result<(), GenomeConnectomeEditError<FIQ>> = Ok(());
            for (_, bundle, _) in &added {
                if let Err(failure) = self.remove_axon_bundle(*bundle).await {
                    undone = Err(failure);
                    break;
                }
            }
            let resumed = self.resume_after_edit(edit_paused).await;
            if let Err(failure) = undone {
                return Err(failure.into());
            }
            resumed?;
            return Err(match error {
                GenomeConnectomeEditError::EngineDamaged => Error::EngineDamaged,
                other => Error::AddRefused(other),
            });
        }

        // Then the old ones go. They were all asked about, so only a damaged connectome fails
        let mut removed: Result<(), GenomeConnectomeEditError<FIQ>> = Ok(());
        for bundle in &old_bundles {
            if let Err(error) = self.remove_axon_bundle(*bundle).await {
                removed = Err(error);
                break;
            }
        }
        if removed.is_ok() {
            self.forget_mapping(&pair);
            self.remember_mapping(pair, added);
        }
        let resumed = self.resume_after_edit(edit_paused).await;
        removed?;
        Ok(resumed?)
    }

    /// Notes in the genome a mapping that the connectome holds: its entries, the uses of their connectivity rules, and the connection on both
    /// areas
    fn remember_mapping(
        &mut self,
        pair: CorticalMappingVoxelToVoxelIdentifier,
        added: AddedEntries<FIQ>,
    ) {
        let mut entries = HashMap::new();
        let mut context = CorticalMappingDesignerContext { axon_bundle_indexes: HashMap::new() };
        for (new, bundle, generator) in added {
            let entry = MappingEntryID::new_random();
            context.axon_bundle_indexes.insert(entry, bundle);
            entries.insert(entry, CorticalMappingEntryContainer::new(new.rule, generator, new.delay));
            if let Some((_, uses)) = self.connectivity_rules.get_mut(&new.rule) {
                uses.number_uses += 1;
            }
        }
        if let Some((_, area)) = self.cortical_areas.get_mut(&pair.source) {
            area.outgoing_mappings.insert(pair.destination);
        }
        if let Some((_, area)) = self.cortical_areas.get_mut(&pair.destination) {
            area.incoming_mappings.insert(pair.source);
        }
        self.mappings_voxel_to_voxel.insert(pair, (CorticalMappingVoxelToVoxelContainer::new(entries), context));
    }
}

//endregion
