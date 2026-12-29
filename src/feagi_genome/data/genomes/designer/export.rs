//! The running genome as a genome that can be saved

use super::{GenomeConnectomeEditError, GenomeDesigner};
use std::collections::HashMap;
use std::ops::Range;
use crate::basis::neurons::{CorticalAreaNeuronCount, CorticalAreaNeuronLocalIndex};
use crate::feagi_connectome::connectome_basis::neuron_layout::{CorticalLayoutContextEnum, NeuronLayoutParameters};
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::neurogenesis::{NeurogenesisMethod, NeurogenesisStorageOrGenerator};
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::{quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit, NMFeagiLegacyMemoryQuantEnum};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::stored_links::{StoredLearnedLink, StoredLearnedSources};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::NMFeagiLegacyMemoryDataNeuronInternal;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::basis::cortical_area::processing::memory::CSTProcessingMemoryNMEnum;
use crate::feagi_genome::basis::cortical_area::processing::CTProcessingEnum;
use crate::feagi_genome::basis::cortical_area::{CSTNeurogenesisTag, CorticalTypedEnum};
use crate::feagi_genome::basis::cortical_mapping::learned_mapping::CorticalMappingLearnedMappingIdentifier;
use crate::feagi_genome::basis::cortical_mapping::memory_input::{CorticalMappingMemoryInput, CorticalMappingMemoryInputIdentifier};
use crate::feagi_genome::data::genomes::storage::StoredLearned;
use crate::feagi_genome::data::genomes::storage::sealed::{GenesisDensity, GenesisDensityStorageOrGenerator};
use crate::feagi_genome::data::genomes::storage::GenomeStorageFull;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::{
    AxonBundleSynapseRange, ConnectomeReshapeStepAxonBundleReadOut, ConnectomeReshapeStepCorticalAreaReadOut,
    ConnectomeReshapeStepLearnedLinksReadOut, ConnectomeReshapeStepResultantEnum, LearnedLinkRange,
};
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMInternalDataTag;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMV2VInternalDataTag;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::storage::{
    VoxelToVoxelInternalData,
};
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, AxonBundleLocalSynapseIndex, EngineAxonBundleIndex, SynapseCount, SynapseV2VModelDefinition};
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::container::{CorticalMappingEntryContainer, CorticalMappingVoxelToVoxelContainer};
use crate::feagi_genome::data::containers::brain_region::BrainRegionContainer;
use crate::feagi_genome::data::containers::cortical_area::CorticalAreaContainer;
use crate::feagi_genome::data::genomes::storage::GenomeStorageLite;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticQuantEnum;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisGeneratorTag;
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;

/// The birth number of the memory in each slot of a memory area, None for an empty slot. None for other areas
pub(in crate::feagi_genome::data::genomes) fn memory_births<FIQ: FeagiIndexQuantization>(
    neurogenesis: &CorticalTypedEnum<CSTNeurogenesisTag<NMNeurogenesisStorageOrGeneratorTag<FIQ>>>,
) -> Option<Vec<Option<u32>>> {
    let CorticalTypedEnum::Processing(CTProcessingEnum::Memory(CSTProcessingMemoryNMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(
        memory,
    )))) = neurogenesis
    else {
        return None;
    };
    // A memory area without saved data holds no memories
    let NeurogenesisStorageOrGenerator::Storage(storage) = memory else {
        return Some(Vec::new());
    };
    let layout = storage.get_neuron_layout();
    let slots = 0..layout.get_number_neurons_to_allocate_for().quant_to_usize();
    Some(
        slots
            .map(|slot| {
                let neuron: NMFeagiLegacyMemoryDataNeuronInternal<NMFeagiLegacyMemoryQuantStandard32Bit> =
                    storage.spawn_neuron_data_at(layout, &CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(slot)).0;
                neuron.memory.is_in_use().then_some(neuron.memory.birth_number)
            })
            .collect(),
    )
}

/// The generator of an entry once more. What it learned, and what belongs to the running brain, starts over
fn copy_of<FIQ: FeagiIndexQuantization>(
    synapse: &SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>,
) -> SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>> {
    let mapper = match synapse {
        SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator)) => generator.connectivity_rule().clone(),
        SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(generator)) => generator.connectivity_rule().clone(),
    };
    synapse.copy_parameters().into_generator_with_mapper(mapper)
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// A copy of the genome as it is now, with every edit made since it was loaded. Learned data is not part of it. Doesn't ask
    /// the connectome
    pub(in crate::feagi_genome) fn to_storage(&self) -> GenomeStorageLite<FIQ> {
        // Taken apart, so that a new part of the designer doesn't compile until it is saved or left out here
        let Self {
            connectome: _,
            state: _,
            target_frequency,
            visualization_change_counter: _,
            root_brain_region,
            inner_brain_regions,
            cortical_areas,
            connectivity_rules,
            mappings_voxel_to_voxel,
            memory_inputs,
            learned_mappings,
            modulators,
            modulator_places: _,
            sent_modulation: _,
            is_engine_damaged: _,
            areas_used_by_agents: _,
            owner_sessions: _,
            unit_owners,
            owner_scope,
            learned_counts: _,
            learned_counts_read: _,
            learned_counts_failed: _,
        } = self;

        GenomeStorageLite {
            target_frequency: *target_frequency,
            root_brain_region: BrainRegionContainer::clone(&root_brain_region.0),
            inner_brain_regions: inner_brain_regions.iter().map(|(id, (region, _))| (*id, region.clone())).collect(),
            cortical_areas: cortical_areas
                .iter()
                .map(|(id, (area, _))| {
                    // Taken apart, so that a new field has to be copied here too
                    let CorticalAreaContainer {
                        metadata,
                        positioning,
                        parent_region,
                        neurogenesis,
                        unit_area,
                        modulators,
                        visible,
                        sub_group,
                        _p,
                    } = area;
                    let mut copy = CorticalAreaContainer::new(
                        metadata.clone(),
                        *positioning,
                        *parent_region,
                        neurogenesis.copy_neurogenesis_as_generator(),
                        *unit_area,
                        modulators.clone(),
                    );
                    copy.visible = *visible;
                    copy.sub_group = sub_group.clone();
                    (*id, copy)
                })
                .collect(),
            connectivity_rules: connectivity_rules.iter().map(|(id, (rule, _))| (*id, rule.clone())).collect(),
            mappings_voxel_to_voxel: mappings_voxel_to_voxel
                .iter()
                .map(|(id, (mapping, _))| {
                    let entries = mapping
                        .get_mappings()
                        .iter()
                        .map(|(entry_id, entry)| {
                            let copy = CorticalMappingEntryContainer::new(
                                entry.connectivity_rule_id(),
                                copy_of(entry.synapse_model_parameters()),
                                entry.delay(),
                                entry.modulators().to_vec(),
                            );
                            (*entry_id, copy)
                        })
                        .collect();
                    (*id, CorticalMappingVoxelToVoxelContainer::new(entries))
                })
                .collect(),
            memory_inputs: memory_inputs.clone(),
            learned_mappings: learned_mappings.clone(),
            modulators: modulators.clone(),
            unit_owners: unit_owners.clone(),
            owner_scope: owner_scope.clone(),
            learned: None,
        }
    }
}

/// Why the running brain could not be read out
#[derive(Debug)]
pub(in crate::feagi_genome) enum ReadOutError<FIQ: FeagiIndexQuantization> {
    Connectome(GenomeConnectomeEditError<FIQ>),
    /// The connectome answered with something else than it was asked for
    OtherAnswer,
    /// The connectome and the genome don't agree on an area or connection, or on its size
    Mismatch,
}

impl<FIQ: FeagiIndexQuantization> core::fmt::Display for ReadOutError<FIQ> {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Connectome(error) => write!(formatter, "{error}"),
            Self::OtherAnswer => formatter.write_str("The connectome answered with something else"),
            Self::Mismatch => formatter.write_str("The connectome and the genome don't agree"),
        }
    }
}

/// If the synapses of the entry learn, as its model says
fn learns<FIQ: FeagiIndexQuantization>(synapse: &SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>) -> bool {
    match synapse {
        SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(_)) => <SMV2VMultiplierFloat32Definition as SynapseV2VModelDefinition>::IS_TRAINABLE,
        SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(_)) => <SMV2VPlasticFloat32Definition as SynapseV2VModelDefinition>::IS_TRAINABLE,
    }
}

/// How many synapses the rule of the entry makes
fn synapses_of_rule<FIQ: FeagiIndexQuantization>(synapse: &SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>) -> usize {
    match synapse {
        SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator)) => generator.connectivity_rule().number_of_neuron_pairs().quant_to_usize(),
        SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(generator)) => generator.connectivity_rule().number_of_neuron_pairs().quant_to_usize(),
    }
}

fn synapses_read(data: &SMV2VData<SMV2VInternalDataTag>) -> usize {
    match data {
        SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(data)) => data.synapses.0.len(),
        SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(data)) => data.synapses.0.len(),
    }
}

/// A bundle to read, with the rule of its entry
type WantedBundle<'a, FIQ> = (
    EngineAxonBundleIndex<<FIQ as FeagiIndexQuantization>::AxonBundleIndexCountQuant>,
    &'a SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>,
);

/// The bytes one synapse of the entry holds
fn bytes_per_synapse<FIQ: FeagiIndexQuantization>(synapse: &SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>) -> usize {
    match synapse {
        SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(_)) => size_of::<<SMV2VMultiplierFloat32Definition as SynapseV2VModelDefinition>::SynapseDataInternal>(),
        SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(_)) => size_of::<<SMV2VPlasticFloat32Definition as SynapseV2VModelDefinition>::SynapseDataInternal>(),
    }
}

/// Puts the data of the next range of a bundle after the data so far. False if it is not of the model of the rule, or has not
/// `count` synapses
fn add_range<FIQ: FeagiIndexQuantization>(
    rule: &SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>,
    so_far: &mut Option<SMV2VData<SMV2VInternalDataTag>>,
    next: SMV2VData<SMV2VInternalDataTag>,
    count: usize,
) -> bool {
    fn append<SM: SynapseV2VModelDefinition>(so_far: &mut VoxelToVoxelInternalData<SM>, mut next: VoxelToVoxelInternalData<SM>) {
        so_far.synapses.0.append(&mut next.synapses.0);
        so_far.axon_bundle = next.axon_bundle;
    }
    let is_of_rule = matches!(
        (rule, &next),
        (SMV2VData::Multiplier(_), SMV2VData::Multiplier(_)) | (SMV2VData::Plastic(_), SMV2VData::Plastic(_))
    );
    if !is_of_rule || synapses_read(&next) != count {
        return false;
    }
    match (so_far, next) {
        (so_far @ None, next) => *so_far = Some(next),
        (Some(SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(so_far))), SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(next))) => append(so_far, next),
        (Some(SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(so_far))), SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(next))) => append(so_far, next),
        (Some(SMV2VData::Multiplier(_)), SMV2VData::Plastic(_)) | (Some(SMV2VData::Plastic(_)), SMV2VData::Multiplier(_)) => return false,
    }
    true
}

//region Planning the steps of a read out

/// The links read for one learned mapping
type ReadLinks<FIQ> = (CorticalMappingLearnedMappingIdentifier, StoredLearnedSources<<FIQ as FeagiIndexQuantization>::NeuronIndexCountQuant>);

/// The most bytes one step reads out, as the next burst waits for the copy
pub(super) const MOST_BYTES_PER_STEP: usize = 2 * 1024 * 1024;
/// What each area or range of a step counts besides its data, so that many tiny ones are bounded too
pub(super) const BYTES_PER_ITEM: usize = 64;

/// The areas of each step, from the bytes of each area: as many whole ones as fit, and at least one
pub(super) fn plan_areas(bytes: &[usize]) -> Vec<Range<usize>> {
    let mut steps = Vec::new();
    let (mut start, mut used) = (0, 0_usize);
    for (area, bytes) in bytes.iter().enumerate() {
        let cost = bytes.saturating_add(BYTES_PER_ITEM);
        if area > start && used.saturating_add(cost) > MOST_BYTES_PER_STEP {
            steps.push(start..area);
            (start, used) = (area, 0);
        }
        used = used.saturating_add(cost);
    }
    if start < bytes.len() {
        steps.push(start..bytes.len());
    }
    steps
}

/// Synapses of the bundle at this place in the list
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PlannedRange {
    pub(super) bundle: usize,
    pub(super) first: usize,
    pub(super) count: usize,
}

/// The ranges of each step, from the synapses of each bundle and the bytes of one. A bundle that doesn't fit is split, and each
/// bundle has at least one range, also without synapses
pub(super) fn plan_ranges(bundles: &[(usize, usize)]) -> Vec<Vec<PlannedRange>> {
    let mut steps = Vec::new();
    let mut step = Vec::new();
    let mut room = MOST_BYTES_PER_STEP;
    for (bundle, &(synapses, each)) in bundles.iter().enumerate() {
        let mut first = 0;
        loop {
            // Synapses without data all fit
            let fit = room.saturating_sub(BYTES_PER_ITEM).checked_div(each).unwrap_or(usize::MAX);
            if !step.is_empty() && (room < BYTES_PER_ITEM || (fit == 0 && first < synapses)) {
                steps.push(std::mem::take(&mut step));
                room = MOST_BYTES_PER_STEP;
                continue;
            }
            // At least one, so that it always gets further
            let count = (synapses - first).min(fit.max(1));
            step.push(PlannedRange { bundle, first, count });
            room = room.saturating_sub(count.saturating_mul(each).saturating_add(BYTES_PER_ITEM));
            first += count;
            if first == synapses {
                break;
            }
        }
    }
    if !step.is_empty() {
        steps.push(step);
    }
    steps
}

//endregion

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// The genome with what the engine holds: what was learned for a Genome+, and for a `connectome` every area and connection.
    /// Edits nothing and doesn't pause bursting
    // Mutable, as it asks the connectome
    #[allow(clippy::wrong_self_convention)]
    pub(in crate::feagi_genome) async fn to_storage_full(&mut self, connectome: bool) -> Result<GenomeStorageFull<FIQ>, ReadOutError<FIQ>> {
        let genome = self.to_storage();

        // Before the areas: see [`Self::keep_links_of_held_memories`]
        let links = self.read_learned_links(&genome).await?;

        // Read in the order the areas are gone through below
        let areas: Vec<_> = genome.cortical_areas.into_iter().collect();
        let mut wanted = Vec::new();
        for (id, area) in &areas {
            if connectome || area.neurogenesis.is_trainable() {
                let (_, context) = self.cortical_areas.get(id).ok_or(ReadOutError::Mismatch)?;
                wanted.push((context.cortical_area_index, area.neurogenesis.internal_data_bytes()));
            }
        }
        let mut areas_read = self.read_areas(wanted).await?.into_iter();

        let mut cortical_areas = HashMap::new();
        for (id, area) in areas {
            let CorticalAreaContainer { metadata, positioning, parent_region, neurogenesis, unit_area, modulators, visible, sub_group, _p } = area;
            let neurogenesis = if connectome || neurogenesis.is_trainable() {
                let data = areas_read.next().ok_or(ReadOutError::OtherAnswer)?;
                neurogenesis.with_internal_data(data).ok_or(ReadOutError::OtherAnswer)?
            } else {
                neurogenesis.into_storage_or_generator::<FIQ>()
            };
            let mut copy = CorticalAreaContainer::new(metadata, positioning, parent_region, neurogenesis, unit_area, modulators);
            copy.visible = visible;
            copy.sub_group = sub_group;
            cortical_areas.insert(id, copy);
        }

        // Read in the order the entries are gone through below
        let mappings: Vec<_> = genome.mappings_voxel_to_voxel.into_iter().collect();
        let mut wanted = Vec::new();
        for (id, mapping) in &mappings {
            for (entry_id, entry) in mapping.get_mappings() {
                if connectome || learns(entry.synapse_model_parameters()) {
                    let bundle = self.mappings_voxel_to_voxel.get(id).and_then(|(_, context)| context.axon_bundle_indexes.get(entry_id));
                    wanted.push((*bundle.ok_or(ReadOutError::Mismatch)?, entry.synapse_model_parameters()));
                }
            }
        }
        let mut bundles_read = self.read_bundles(wanted).await?.into_iter();

        let mut mappings_voxel_to_voxel = HashMap::new();
        for (id, mapping) in mappings {
            let mut entries = HashMap::new();
            for (entry_id, entry) in mapping.get_mappings() {
                let generator = copy_of(entry.synapse_model_parameters());
                let synapse = if connectome || learns(&generator) {
                    let data = bundles_read.next().ok_or(ReadOutError::OtherAnswer)?;
                    GenesisDensityStorageOrGenerator::load_synaptogenesis(generator, Some(data)).map_err(|_| ReadOutError::Mismatch)?
                } else {
                    generator.into()
                };
                let copy = CorticalMappingEntryContainer::new(entry.connectivity_rule_id(), synapse, entry.delay(), entry.modulators().to_vec());
                entries.insert(*entry_id, copy);
            }
            mappings_voxel_to_voxel.insert(id, CorticalMappingVoxelToVoxelContainer::new(entries));
        }

        let learned = Self::keep_links_of_held_memories(&genome.memory_inputs, &cortical_areas, links);

        Ok(GenomeStorageFull {
            target_frequency: genome.target_frequency,
            root_brain_region: genome.root_brain_region,
            inner_brain_regions: genome.inner_brain_regions,
            cortical_areas,
            connectivity_rules: genome.connectivity_rules,
            mappings_voxel_to_voxel,
            memory_inputs: genome.memory_inputs,
            learned_mappings: genome.learned_mappings,
            modulators: genome.modulators,
            unit_owners: genome.unit_owners,
            owner_scope: genome.owner_scope,
            learned: Some(learned),
        })
    }

    /// The links of every learned mapping, in the order of the learned mappings. Read while the brain runs, in steps that
    /// each copy about [`MOST_BYTES_PER_STEP`] of links at the most
    async fn read_learned_links(&mut self, genome: &GenomeStorageLite<FIQ>) -> Result<Vec<ReadLinks<FIQ>>, ReadOutError<FIQ>> {
        let mut mappings = Vec::with_capacity(genome.learned_mappings.len());
        for mapping in genome.learned_mappings.keys() {
            mappings.push((mapping.sort_key().map_err(|_| ReadOutError::Mismatch)?, *mapping));
        }
        mappings.sort_by(|left, right| left.0.cmp(&right.0));
        let most_links = MOST_BYTES_PER_STEP / size_of::<StoredLearnedLink<FIQ::NeuronIndexCountQuant, f32>>();

        let mut read = Vec::new();
        for (_, mapping) in mappings {
            let index_of = |id| self.cortical_areas.get(id).map(|(_, context)| context.cortical_area_index).ok_or(ReadOutError::Mismatch);
            let (source_index, destination_index) = (index_of(&mapping.source)?, index_of(&mapping.destination)?);
            let slots = genome
                .cortical_areas
                .get(&mapping.source)
                .map(|area| match area.neurogenesis.get_layout_cortical_context::<FIQ>() {
                    CorticalLayoutContextEnum::Linear(count) => count.quant_to_usize(),
                    CorticalLayoutContextEnum::Voxel(dimensions) => {
                        dimensions.as_slice().iter().map(|side| side.quant_to_usize()).product()
                    }
                })
                .ok_or(ReadOutError::Mismatch)?;

            let mut sources = Vec::new();
            let mut first = 0;
            while first < slots {
                let range = LearnedLinkRange {
                    source_index,
                    destination_index,
                    first: CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(first),
                    count: CorticalAreaNeuronCount::quant_from_usize_unchecked(slots - first),
                    most_links: SynapseCount::quant_from_usize_unchecked(most_links),
                };
                let step = ConnectomeReshapeStepLearnedLinksReadOut { ranges: vec![range] };
                let answer = self.request_edit(step.into()).await.map_err(ReadOutError::Connectome)?;
                let ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::LearnedLinksReadOut(mut answer)) = answer else {
                    return Err(ReadOutError::OtherAnswer);
                };
                let (Some(part), true) = (answer.ranges.pop(), answer.ranges.is_empty()) else {
                    return Err(ReadOutError::OtherAnswer);
                };
                first += part.covered.quant_to_usize();
                let StoredLearnedSources::Float32(part) = part.sources;
                sources.extend(part);
            }
            read.push((mapping, StoredLearnedSources::Float32(sources)));
        }
        Ok(read)
    }

    /// The links whose two memories are still in the areas, which were read after the links. A link is only freed with one of
    /// its memories, so those kept were all there at once: within the mapping's limit and no pair twice
    pub(super) fn keep_links_of_held_memories(
        memory_inputs: &HashMap<CorticalMappingMemoryInputIdentifier, CorticalMappingMemoryInput>,
        areas: &HashMap<CorticalIdentifier, CorticalAreaContainer<FIQ, NMNeurogenesisStorageOrGeneratorTag<FIQ>>>,
        links: Vec<ReadLinks<FIQ>>,
    ) -> StoredLearned<FIQ::NeuronIndexCountQuant> {
        // By slot, the birth number of the memory in it. Areas that hold no memories are not listed
        let births: HashMap<CorticalIdentifier, Vec<Option<u32>>> =
            areas.iter().filter_map(|(id, area)| Some((*id, memory_births::<FIQ>(&area.neurogenesis)?))).collect();
        let is_held = |area: &CorticalIdentifier, slot: usize, birth: Option<u32>| match births.get(area) {
            Some(births) => birth.is_some() && births.get(slot) == Some(&birth),
            None => birth.is_none(),
        };
        let links = links
            .into_iter()
            .filter_map(|(mapping, StoredLearnedSources::Float32(mut sources))| {
                sources.retain_mut(|source| {
                    source.links.retain(|link| is_held(&mapping.destination, link.destination.quant_to_usize(), link.destination_birth));
                    is_held(&mapping.source, source.source.quant_to_usize(), Some(source.birth)) && !source.links.is_empty()
                });
                (!sources.is_empty()).then_some((mapping, StoredLearnedSources::Float32(sources)))
            })
            .collect();
        // Replay patterns are not saved yet
        let replay_patterns_left_out = memory_inputs
            .iter()
            .any(|(id, input)| input.twin.is_some() && births.get(&id.memory).is_some_and(|births| births.iter().any(Option::is_some)));
        StoredLearned { links, replay_patterns_left_out }
    }

    /// What each of these areas, given with the bytes it holds, holds, in their order
    async fn read_areas(
        &mut self,
        areas: Vec<(EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>, usize)>,
    ) -> Result<Vec<NMEnum<NMInternalDataTag>>, ReadOutError<FIQ>> {
        let (areas, bytes): (Vec<_>, Vec<_>) = areas.into_iter().unzip();
        let mut read = Vec::with_capacity(areas.len());
        for planned in plan_areas(&bytes) {
            let asked = planned.len();
            let step = ConnectomeReshapeStepCorticalAreaReadOut { areas: areas[planned].to_vec() };
            let answer = self.request_edit(step.into()).await.map_err(ReadOutError::Connectome)?;
            let ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaReadOut(answer)) = answer else {
                return Err(ReadOutError::OtherAnswer);
            };
            if answer.areas.len() != asked {
                return Err(ReadOutError::OtherAnswer);
            }
            read.extend(answer.areas);
        }
        Ok(read)
    }

    /// What each of these bundles, given with the rule of its entry, holds, in their order
    async fn read_bundles(
        &mut self,
        bundles: Vec<WantedBundle<'_, FIQ>>,
    ) -> Result<Vec<SMV2VData<SMV2VInternalDataTag>>, ReadOutError<FIQ>> {
        let sizes: Vec<_> = bundles.iter().map(|(_, rule)| (synapses_of_rule(rule), bytes_per_synapse(rule))).collect();
        let mut read: Vec<Option<SMV2VData<SMV2VInternalDataTag>>> = bundles.iter().map(|_| None).collect();
        for planned in plan_ranges(&sizes) {
            let ranges = planned
                .iter()
                .map(|range| AxonBundleSynapseRange {
                    bundle: bundles[range.bundle].0,
                    first: AxonBundleLocalSynapseIndex::quant_from_usize_unchecked(range.first),
                    count: AxonBundleLocalSynapseCount::quant_from_usize_unchecked(range.count),
                })
                .collect();
            let step = ConnectomeReshapeStepAxonBundleReadOut { ranges };
            let answer = self.request_edit(step.into()).await.map_err(ReadOutError::Connectome)?;
            let ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::AxonBundleReadOut(answer)) = answer else {
                return Err(ReadOutError::OtherAnswer);
            };
            if answer.ranges.len() != planned.len() {
                return Err(ReadOutError::OtherAnswer);
            }
            for (range, data) in planned.into_iter().zip(answer.ranges) {
                if !add_range(bundles[range.bundle].1, &mut read[range.bundle], data, range.count) {
                    return Err(ReadOutError::OtherAnswer);
                }
            }
        }
        read.into_iter().map(|data| data.ok_or(ReadOutError::OtherAnswer)).collect()
    }
}
