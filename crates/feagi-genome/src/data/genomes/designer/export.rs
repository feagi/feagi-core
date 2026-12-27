//! The running genome as a genome that can be saved

use super::{GenomeConnectomeEditError, GenomeDesigner};
use std::collections::HashMap;
use crate::data::genomes::storage::sealed::{GenesisDensity, GenesisDensityStorageOrGenerator};
use crate::data::genomes::storage::GenomeStorageFull;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_connectome::connectome_burst::burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use feagi_connectome::connectome_burst::burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepAxonBundleReadOut, ConnectomeReshapeStepCorticalAreaReadOut, ConnectomeReshapeStepResultantEnum,
};
use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::NMInternalDataTag;
use feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::NMEnum;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::{SMV2VInternalDataTag, SMV2VInternalPageTag};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::storage::{
    VoxelToVoxelInternalData, VoxelToVoxelInternalPage, VoxelToVoxelSynapseInternalStorage,
};
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseIndex, EngineAxonBundleIndex, SynapseV2VModelDefinition};
use crate::basis::cortical_mapping::voxel_to_voxel::container::{CorticalMappingEntryContainer, CorticalMappingVoxelToVoxelContainer};
use crate::data::containers::brain_region::BrainRegionContainer;
use crate::data::containers::cortical_area::CorticalAreaContainer;
use crate::data::genomes::storage::GenomeStorageLite;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticQuantEnum;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::SMVoxelToVoxelSynaptogenesisGeneratorTag;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;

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
    pub(crate) fn to_storage(&self) -> GenomeStorageLite<FIQ> {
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
            is_engine_damaged: _,
            areas_used_by_agents: _,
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
        }
    }
}

/// Why the running brain could not be read out
#[derive(Debug)]
// Read by the download requests, which come next
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) enum ReadOutError<FIQ: FeagiIndexQuantization> {
    Connectome(GenomeConnectomeEditError<FIQ>),
    /// The connectome answered with something else than it was asked for
    OtherAnswer,
    /// The connectome and the genome don't agree on an area or connection, or on its size
    Mismatch,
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

/// Puts `next` after `pages`. False if they are of different models
fn add_page(pages: &mut SMV2VData<SMV2VInternalPageTag>, next: SMV2VData<SMV2VInternalPageTag>) -> bool {
    fn append<SM: SynapseV2VModelDefinition>(pages: &mut VoxelToVoxelInternalPage<SM>, mut next: VoxelToVoxelInternalPage<SM>) {
        pages.synapses.append(&mut next.synapses);
        pages.axon_bundle = next.axon_bundle;
    }
    match (pages, next) {
        (SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(pages)), SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(next))) => append(pages, next),
        (SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(pages)), SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(next))) => append(pages, next),
        (SMV2VData::Multiplier(_), SMV2VData::Plastic(_)) | (SMV2VData::Plastic(_), SMV2VData::Multiplier(_)) => return false,
    }
    true
}

/// If the last page is among the pages
fn is_complete(pages: &SMV2VData<SMV2VInternalPageTag>) -> bool {
    match pages {
        SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(page)) => page.axon_bundle.is_some(),
        SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(page)) => page.axon_bundle.is_some(),
    }
}

/// The pages of a whole bundle as its internal data. None if the last page is missing
fn joined(pages: SMV2VData<SMV2VInternalPageTag>) -> Option<SMV2VData<SMV2VInternalDataTag>> {
    fn whole<SM: SynapseV2VModelDefinition>(page: VoxelToVoxelInternalPage<SM>) -> Option<VoxelToVoxelInternalData<SM>> {
        Some(VoxelToVoxelInternalData {
            synapses: VoxelToVoxelSynapseInternalStorage(page.synapses),
            axon_bundle: page.axon_bundle?,
        })
    }
    Some(match pages {
        SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(page)) => SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(whole(page)?)),
        SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(page)) => SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(whole(page)?)),
    })
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// The genome with what the engine holds: what was learned for a Genome+, and for a `connectome` every area and connection.
    /// Edits nothing and doesn't pause bursting
    // Called by the download requests, which come next
    #[cfg_attr(not(test), allow(dead_code))]
    // Mutable, as it asks the connectome
    #[allow(clippy::wrong_self_convention)]
    pub(crate) async fn to_storage_full(&mut self, connectome: bool) -> Result<GenomeStorageFull<FIQ>, ReadOutError<FIQ>> {
        let genome = self.to_storage();

        // Read in the order the areas are gone through below
        let areas: Vec<_> = genome.cortical_areas.into_iter().collect();
        let mut wanted = Vec::new();
        for (id, area) in &areas {
            if connectome || area.neurogenesis.is_trainable() {
                let (_, context) = self.cortical_areas.get(id).ok_or(ReadOutError::Mismatch)?;
                wanted.push(context.cortical_area_index);
            }
        }
        let mut areas_read = self.read_areas(wanted).await?.into_iter();

        let mut cortical_areas = HashMap::new();
        for (id, area) in areas {
            let CorticalAreaContainer { metadata, positioning, parent_region, neurogenesis, unit_area, modulators, visible, sub_group, _p } = area;
            let neurogenesis = if connectome || neurogenesis.is_trainable() {
                let data = areas_read.next().ok_or(ReadOutError::OtherAnswer)?;
                neurogenesis.with_internal_data(data).ok_or(ReadOutError::Mismatch)?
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
                    wanted.push(*bundle.ok_or(ReadOutError::Mismatch)?);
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
                    if synapses_read(&data) != synapses_of_rule(&generator) {
                        return Err(ReadOutError::Mismatch);
                    }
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
        })
    }

    /// What each of these areas holds, in their order. Several areas per step, as many as the engine copies between two bursts
    async fn read_areas(
        &mut self,
        mut areas: Vec<EngineCorticalIndex<FIQ::CorticalAreaIndexCountQuant>>,
    ) -> Result<Vec<NMEnum<NMInternalDataTag>>, ReadOutError<FIQ>> {
        let mut read = Vec::with_capacity(areas.len());
        while !areas.is_empty() {
            let step = ConnectomeReshapeStepCorticalAreaReadOut { areas: areas.clone() };
            let answer = self.request_edit(step.into()).await.map_err(ReadOutError::Connectome)?;
            let ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaReadOut(answer)) = answer else {
                return Err(ReadOutError::OtherAnswer);
            };
            if answer.areas.is_empty() || answer.areas.len() > areas.len() {
                return Err(ReadOutError::OtherAnswer);
            }
            areas.drain(..answer.areas.len());
            read.extend(answer.areas);
        }
        Ok(read)
    }

    /// What each of these bundles holds, in their order. Page by page, so that no burst waits for more than one full page
    async fn read_bundles(
        &mut self,
        mut bundles: Vec<EngineAxonBundleIndex<FIQ::AxonBundleIndexCountQuant>>,
    ) -> Result<Vec<SMV2VData<SMV2VInternalDataTag>>, ReadOutError<FIQ>> {
        let mut read = Vec::with_capacity(bundles.len());
        // The pages so far of the first bundle of the list
        let mut pages: Option<SMV2VData<SMV2VInternalPageTag>> = None;
        let mut first = AxonBundleLocalSynapseIndex::quant_from_usize_unchecked(0);
        while !bundles.is_empty() {
            let step = ConnectomeReshapeStepAxonBundleReadOut { bundles: bundles.clone(), first };
            let answer = self.request_edit(step.into()).await.map_err(ReadOutError::Connectome)?;
            let ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::AxonBundleReadOut(answer)) = answer else {
                return Err(ReadOutError::OtherAnswer);
            };
            let done_before = read.len();
            for copied in answer.bundles {
                let so_far = match pages.take() {
                    None => copied.page,
                    Some(mut so_far) => {
                        if !add_page(&mut so_far, copied.page) {
                            return Err(ReadOutError::OtherAnswer);
                        }
                        so_far
                    }
                };
                if is_complete(&so_far) {
                    read.push(joined(so_far).ok_or(ReadOutError::OtherAnswer)?);
                } else {
                    pages = Some(so_far);
                }
            }
            let done = read.len() - done_before;
            // Without progress this would ask forever
            if done == 0 && answer.next.quant_to_usize() <= first.quant_to_usize() {
                return Err(ReadOutError::OtherAnswer);
            }
            bundles.drain(..done.min(bundles.len()));
            first = answer.next;
        }
        Ok(read)
    }
}
