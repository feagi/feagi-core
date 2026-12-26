//! The running genome as a genome that can be saved

use super::GenomeDesigner;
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
