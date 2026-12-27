//! The one way parts of a genome go into the connectome and the designer, in the order they depend on each other

use super::{GenomeDesigner, LoadGenomeError};
use crate::feagi_genome::basis::brain_region::BrainRegionID;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::basis::cortical_mapping::learned_mapping::{CorticalMappingLearnedMapping, CorticalMappingLearnedMappingIdentifier};
use crate::feagi_genome::basis::cortical_mapping::memory_input::{CorticalMappingMemoryInput, CorticalMappingMemoryInputIdentifier};
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{ConnectivityRuleIdentifier, ConnectivityRuleMappingContainerEnum};
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::container::CorticalMappingVoxelToVoxelContainer;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::CorticalMappingVoxelToVoxelIdentifier;
use crate::feagi_genome::basis::modulator::ModulatorID;
use crate::feagi_genome::data::containers::brain_region::{BrainRegionContainer, BrainRegionHierarchyContextInner};
use crate::feagi_genome::data::containers::cortical_area::CorticalAreaContainer;
use crate::feagi_genome::data::containers::modulator::ModulatorContainer;
use crate::feagi_genome::data::genomes::storage::sealed::GenesisDensity;
use crate::feagi_genome::data::genomes::storage::GenomeStorage;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::collections::HashMap;

/// Parts to insert. Their IDs must be free in the designer, and all they name must be in it or among them.
pub(in crate::feagi_genome) struct InsertParts<FIQ: FeagiIndexQuantization, Density: GenesisDensity> {
    pub(in crate::feagi_genome) inner_brain_regions: HashMap<BrainRegionID, BrainRegionContainer<BrainRegionHierarchyContextInner>>,
    pub(in crate::feagi_genome) connectivity_rules: HashMap<ConnectivityRuleIdentifier, ConnectivityRuleMappingContainerEnum<FIQ>>,
    pub(in crate::feagi_genome) cortical_areas: HashMap<CorticalIdentifier, CorticalAreaContainer<FIQ, Density::NeurogenesisTag<FIQ>>>,
    pub(in crate::feagi_genome) mappings_voxel_to_voxel:
        HashMap<CorticalMappingVoxelToVoxelIdentifier, CorticalMappingVoxelToVoxelContainer<FIQ, Density::SynaptogenesisTag<FIQ>>>,
    pub(in crate::feagi_genome) memory_inputs: HashMap<CorticalMappingMemoryInputIdentifier, CorticalMappingMemoryInput>,
    pub(in crate::feagi_genome) learned_mappings: HashMap<CorticalMappingLearnedMappingIdentifier, CorticalMappingLearnedMapping>,
    pub(in crate::feagi_genome) modulators: HashMap<ModulatorID, ModulatorContainer>,
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Inserts the parts and stops at the first refused one; those before it stay, and its modulators are not registered.
    /// Does not resume the connectome or refresh ports.
    pub(in crate::feagi_genome) async fn insert_parts<Density: GenesisDensity>(&mut self, parts: InsertParts<FIQ, Density>) -> Result<(), LoadGenomeError<FIQ>> {
        let InsertParts {
            inner_brain_regions,
            connectivity_rules,
            cortical_areas,
            mappings_voxel_to_voxel,
            memory_inputs,
            learned_mappings,
            modulators,
        } = parts;

        //TODO for connectivity_rule in storage.

        // Parents first, as a region can only be added below a region that is already there
        let root_id = &self.root_brain_region.0.hierarchy.root_id;
        let present = self.inner_brain_regions.iter().map(|(id, (region, _))| ((), id, region));
        let listed = present.chain(inner_brain_regions.iter().map(|(id, region)| ((), id, region))).collect();
        let places: HashMap<BrainRegionID, usize> = match GenomeStorage::<FIQ, Density>::inner_regions_parents_first(root_id, listed) {
            Ok(ordered) => ordered.into_iter().enumerate().map(|(place, (_, id, _))| (*id, place)).collect(),
            Err(region_id) => return Err(LoadGenomeError::UnreachableRegion(region_id)),
        };
        let mut regions: Vec<(BrainRegionID, _)> = inner_brain_regions.into_iter().collect();
        regions.sort_by_key(|(region_id, _)| places[region_id]);
        for (region_id, region) in regions {
            self.insert_inner_brain_region(region_id, region);
        }

        for (connectivity_rule_id, rule) in connectivity_rules {
            self.connectivity_rules.insert(connectivity_rule_id, (rule, Default::default()));
        }

        // TODO vectorize
        // In the order of their IDs, so that the neurons of a genome are numbered the same way at every start. Which of
        // them fire by chance depends on that number
        let mut cortical_areas: Vec<(CorticalIdentifier, _)> = cortical_areas.into_iter().collect();
        cortical_areas.sort_by_key(|(cortical_id, _)| cortical_id.to_bytes());
        for (cortical_id, area) in cortical_areas {
            // A genome missing areas isn't usable, as mappings refer to them
            let name = area.metadata.name.clone();
            self.insert_cortical_area(cortical_id, area)
                .await
                .map_err(|error| LoadGenomeError::CorticalArea { name, error })?;
        }
        // Must be after the cortical areas and connectivity rules, as mappings refer to them. In the order of their IDs, as
        // a neuron adds up its inputs in the order its axon bundles were added, and the order of a sum of floats changes it
        let mut mappings_voxel_to_voxel: Vec<(CorticalMappingVoxelToVoxelIdentifier, _)> = mappings_voxel_to_voxel.into_iter().collect();
        mappings_voxel_to_voxel.sort_by_key(|(mapping_id, _)| (mapping_id.source.to_bytes(), mapping_id.destination.to_bytes()));
        for (mapping_id, mapping) in mappings_voxel_to_voxel {
            let mapping = mapping.convert_synaptogenesis(Density::synaptogenesis_into_storage_or_generator);
            let (source_name, destination_name) = (self.area_name(&mapping_id.source), self.area_name(&mapping_id.destination));
            self.insert_mapping_voxel_to_voxel(mapping_id, mapping)
                .await
                .map_err(|error| LoadGenomeError::Mapping {
                    source_name,
                    destination_name,
                    error,
                })?;
        }

        // After the cortical areas they name. In the order of their encoded IDs, which is the order of
        // the file, so a loaded brain always numbers its twins the same way
        let mut memory_inputs: Vec<(Vec<u8>, CorticalMappingMemoryInputIdentifier, CorticalMappingMemoryInput)> = memory_inputs
            .into_iter()
            .map(|(id, input)| (id.sort_key().expect("Two cortical IDs can always be encoded"), id, input))
            .collect();
        memory_inputs.sort_by(|left, right| left.0.cmp(&right.0));
        for (_, input_id, input) in memory_inputs {
            self.insert_memory_input(input_id, input).await.map_err(LoadGenomeError::MemoryInput)?;
        }

        // After the memory inputs, in the order of the file. A learned mapping needs its two areas, and its source is a memory area
        let mut learned_mappings: Vec<(Vec<u8>, CorticalMappingLearnedMappingIdentifier, CorticalMappingLearnedMapping)> = learned_mappings
            .into_iter()
            .map(|(id, learned)| (id.sort_key().expect("Two cortical IDs can always be encoded"), id, learned))
            .collect();
        learned_mappings.sort_by(|left, right| left.0.cmp(&right.0));
        for (_, learned_id, learned) in learned_mappings {
            self.insert_learned_mapping(learned_id, learned)
                .await
                .map_err(LoadGenomeError::LearnedMapping)?;
        }

        // After everything that can list one, and before the first burst, so that a gate is closed from the start
        self.modulators.extend(modulators);
        if !self.modulators.is_empty() {
            self.send_modulators().await.map_err(LoadGenomeError::Modulators)?;
        }

        Ok(())
    }
}
