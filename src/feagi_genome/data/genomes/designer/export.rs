//! The running genome as a genome that can be saved

use super::{GenomeConnectomeEditError, GenomeDesigner};
use std::collections::HashMap;
use std::ops::Range;
use crate::feagi_genome::genome_worker::genome_server::requests::categories::genome_file::LeftOut;
use crate::feagi_genome::data::genomes::storage::sealed::{GenesisDensity, GenesisDensityStorageOrGenerator};
use crate::feagi_genome::data::genomes::storage::GenomeStorageFull;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use crate::feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::{
    AxonBundleSynapseRange, ConnectomeReshapeStepAxonBundleReadOut, ConnectomeReshapeStepCorticalAreaReadOut,
    ConnectomeReshapeStepResultantEnum,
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
use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, AxonBundleLocalSynapseIndex, EngineAxonBundleIndex, SynapseV2VModelDefinition};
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
        })
    }

    /// What the brain holds that the copy of [`Self::to_storage_full`] does not
    pub(in crate::feagi_genome) async fn left_out(&mut self, connectome: bool) -> Result<LeftOut, ReadOutError<FIQ>> {
        let mut left_out = LeftOut { run_state: connectome, ..LeftOut::default() };
        let learned: Vec<_> = self.learned_mappings.keys().map(|pair| (pair.source, pair.destination)).collect();
        for (source, destination) in learned {
            let report = self.query_learned_mapping(source, destination).await.map_err(ReadOutError::Connectome)?;
            if report.is_some_and(|report| report.links > 0) {
                left_out.learned_links = true;
                break;
            }
        }
        let replaying: Vec<_> = self.memory_inputs.iter().filter(|(_, input)| input.twin.is_some()).map(|(id, _)| id.memory).collect();
        for memory in replaying {
            let report = self.query_memory_area(&memory).await.map_err(ReadOutError::Connectome)?;
            if report.is_some_and(|report| report.memories > 0) {
                left_out.replay_patterns = true;
                break;
            }
        }
        Ok(left_out)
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
