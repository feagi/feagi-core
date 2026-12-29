use crate::feagi_genome::data::genomes::designer::OwnerRecords;
use core::num::NonZeroU32;
use crate::feagi_genome::basis::brain_region::{BrainRegionID};
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::data::containers::brain_region::{BrainRegionContainer, BrainRegionContainerUniversalMut, BrainRegionHierarchyContextInner, BrainRegionHierarchyContextRoot};
use crate::feagi_genome::data::containers::cortical_area::CorticalAreaContainer;
use crate::basis::target_frequency::TargetFrequency;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::stored_links::StoredLearnedSources;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use sealed::{GenesisDensityGeneratorOnly, GenesisDensityStorageOrGenerator};
use std::collections::{HashMap, HashSet};
use crate::feagi_genome::basis::cortical_area::{CorticalSubType, CorticalSubTypeLayoutDefault, CorticalSubTypeNM};
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::inner::CorticalIdentifierInnerEncoder;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{ConnectivityRuleMappingContainerEnum, ConnectivityRuleIdentifier};
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::container::CorticalMappingVoxelToVoxelContainer;
use crate::feagi_genome::basis::cortical_mapping::voxel_to_voxel::CorticalMappingVoxelToVoxelIdentifier;
use crate::feagi_genome::basis::cortical_mapping::learned_mapping::{CorticalMappingLearnedMapping, CorticalMappingLearnedMappingIdentifier};
use crate::feagi_genome::basis::cortical_mapping::memory_input::{CorticalMappingMemoryInput, CorticalMappingMemoryInputIdentifier};
use crate::feagi_genome::basis::modulator::ModulatorID;
use crate::feagi_genome::data::containers::modulator::ModulatorContainer;
// TODO naming disagreements with team, settle this asap!

//region External Types

/// The most links a learned mapping holds when the genome sets none. The engine is always given a number
pub(in crate::feagi_genome) const DEFAULT_MOST_LEARNED_LINKS: NonZeroU32 = NonZeroU32::MIN.saturating_add(999_999);

/// A storage genome that cannot store per element data. Light on memory but cannot hold trained
/// data
pub type GenomeStorageLite<FIQ: FeagiIndexQuantization> = GenomeStorage<FIQ, GenesisDensityGeneratorOnly>;

/// A storage genome that has the ability to hold per element data. Can hold trained data but is
/// not forced to.
pub type GenomeStorageFull<FIQ: FeagiIndexQuantization> = GenomeStorage<FIQ, GenesisDensityStorageOrGenerator>;

/// Enum covering either Lite or Full Storage Genome
pub enum GenomeStorageLiteOrFull<FIQ: FeagiIndexQuantization> {
    Lite(GenomeStorageLite<FIQ>),
    Full(GenomeStorageFull<FIQ>)
}

impl<FIQ: FeagiIndexQuantization> GenomeStorageLiteOrFull<FIQ> {
    /// Whether there is anything besides brain regions. A brain can't start from a genome without cortical areas
    pub fn has_cortical_areas(&self) -> bool {
        match self {
            GenomeStorageLiteOrFull::Lite(genome) => !genome.cortical_areas.is_empty(),
            GenomeStorageLiteOrFull::Full(genome) => !genome.cortical_areas.is_empty(),
        }
    }
}

//endregion

/// A genome that is meant to be exported and saved, and importable again. It prioritizes size over
/// speed.
pub struct GenomeStorage<FIQ: FeagiIndexQuantization, Density: sealed::GenesisDensity> {
    pub(super) target_frequency: TargetFrequency,
    pub(super) root_brain_region: BrainRegionContainer<BrainRegionHierarchyContextRoot>,
    pub(super) inner_brain_regions: HashMap<BrainRegionID, BrainRegionContainer<BrainRegionHierarchyContextInner>>,
    pub(super) cortical_areas: HashMap<CorticalIdentifier, CorticalAreaContainer<FIQ, Density::NeurogenesisTag<FIQ>>>,
    pub(super) connectivity_rules: HashMap<ConnectivityRuleIdentifier, ConnectivityRuleMappingContainerEnum<FIQ>>,
    pub(super) mappings_voxel_to_voxel: HashMap<CorticalMappingVoxelToVoxelIdentifier, CorticalMappingVoxelToVoxelContainer<FIQ, Density::SynaptogenesisTag<FIQ>>>,
    pub(super) memory_inputs: HashMap<CorticalMappingMemoryInputIdentifier, CorticalMappingMemoryInput>,
    pub(super) learned_mappings: HashMap<CorticalMappingLearnedMappingIdentifier, CorticalMappingLearnedMapping>,
    pub(super) modulators: HashMap<ModulatorID, ModulatorContainer>,
    /// Which connecting program owns which areas. A copy that is shared or added to another brain has none
    pub(super) unit_owners: OwnerRecords,
    /// Where the owners were made
    pub(super) owner_scope: Option<String>,
    /// None for a genome, and for a saved brain of a file that doesn't say it (schema 11 and 12)
    pub(super) learned: Option<StoredLearned<FIQ::NeuronIndexCountQuant>>,
}

/// What a saved brain holds of what was learned, besides its areas and connections
#[derive(Clone)]
pub(in crate::feagi_genome) struct StoredLearned<N: QuantizedUnsignedIntegerTrait> {
    /// The links of each learned mapping that has some, in the order of the learned mappings
    pub links: Vec<(CorticalMappingLearnedMappingIdentifier, StoredLearnedSources<N>)>,
    /// The brain had data to play memories back, which is not held
    pub replay_patterns_left_out: bool,
}

impl<FIQ: FeagiIndexQuantization, Density: sealed::GenesisDensity> GenomeStorage<FIQ, Density> {
    /// What this says it holds of what was learned
    pub(in crate::feagi_genome) fn learned(&self) -> Option<&StoredLearned<FIQ::NeuronIndexCountQuant>> {
        self.learned.as_ref()
    }

    /// Names the genome, which is the name of its root region
    pub(in crate::feagi_genome) fn set_title(&mut self, title: String) {
        self.root_brain_region.get_metadata_mut().name = title;
    }

    /// The copy to share: without owners, so its areas are free, with every connection
    pub(in crate::feagi_genome) fn without_owners(mut self) -> Self {
        self.unit_owners.clear();
        self.owner_scope = None;
        self
    }

    /// The refresh rate the genome asks for
    pub fn get_target_frequency(&self) -> TargetFrequency {
        self.target_frequency
    }

    pub fn get_root_brain_region(&self) -> &BrainRegionContainer<BrainRegionHierarchyContextRoot> {
        &self.root_brain_region
    }

    pub fn get_inner_brain_regions(&self) -> &HashMap<BrainRegionID, BrainRegionContainer<BrainRegionHierarchyContextInner>> {
        &self.inner_brain_regions
    }

    pub fn get_cortical_areas(&self) -> &HashMap<CorticalIdentifier, CorticalAreaContainer<FIQ, Density::NeurogenesisTag<FIQ>>> {
        &self.cortical_areas
    }

    pub fn get_connectivity_rules(&self) -> &HashMap<ConnectivityRuleIdentifier, ConnectivityRuleMappingContainerEnum<FIQ>> {
        &self.connectivity_rules
    }

    pub fn get_mappings_voxel_to_voxel(&self) -> &HashMap<CorticalMappingVoxelToVoxelIdentifier, CorticalMappingVoxelToVoxelContainer<FIQ, Density::SynaptogenesisTag<FIQ>>> {
        &self.mappings_voxel_to_voxel
    }

    pub fn get_memory_inputs(&self) -> &HashMap<CorticalMappingMemoryInputIdentifier, CorticalMappingMemoryInput> {
        &self.memory_inputs
    }

    pub fn get_learned_mappings(&self) -> &HashMap<CorticalMappingLearnedMappingIdentifier, CorticalMappingLearnedMapping> {
        &self.learned_mappings
    }

    pub fn get_modulators(&self) -> &HashMap<ModulatorID, ModulatorContainer> {
        &self.modulators
    }

    /// Orders inner region records parents first, keeping order within a depth; errors on the first region unreachable from `root_id`.
    pub(in crate::feagi_genome) fn inner_regions_parents_first<'a, Extra>(
        root_id: &BrainRegionID,
        regions: Vec<(Extra, &'a BrainRegionID, &'a BrainRegionContainer<BrainRegionHierarchyContextInner>)>,
    ) -> Result<Vec<(Extra, &'a BrainRegionID, &'a BrainRegionContainer<BrainRegionHierarchyContextInner>)>, BrainRegionID> {
        let mut remaining = regions;
        let mut placed: HashSet<BrainRegionID> = HashSet::new();
        placed.insert(*root_id);
        let mut ordered = Vec::with_capacity(remaining.len());
        while !remaining.is_empty() {
            let (ready, rest): (Vec<_>, Vec<_>) = remaining
                .into_iter()
                .partition(|(_, _, region)| placed.contains(&region.hierarchy.parent_region));
            if ready.is_empty() {
                return Err(*rest[0].1);
            }
            for record in ready {
                placed.insert(*record.1);
                ordered.push(record);
            }
            remaining = rest;
        }
        Ok(ordered)
    }

    //region Defined

    /// Returns the ID of the root brain region
    pub fn get_root_brain_region_id(&self) -> &BrainRegionID {
        &self.root_brain_region.hierarchy.root_id
    }

    /// Returns None if the brain region is not found at all. Returns true if the id is of the
    /// root, otherwise returns false
    pub fn is_root_region_id(&self, region_id: &BrainRegionID) -> Option<bool> {
        if self.root_brain_region.get_root_id() == region_id {
            Some(true)
        } else if self.inner_brain_regions.contains_key(region_id) {
            Some(false)
        } else {
            None
        }
    }

    /// Returns the brain region ref for an inner region by id
    pub fn get_inner_brain_region(
        &self,
        region_id: &BrainRegionID,
    ) -> Option<&BrainRegionContainer<BrainRegionHierarchyContextInner>> {
        self.inner_brain_regions.get(region_id)
    }

    // TODO redudant by is_root_region_id
    /// Returns true if the given brain region ID is contained by the genome (root or inner)
    pub fn contains_brain_region_id(&self, region_id: &BrainRegionID) -> bool {
        if self.root_brain_region.get_root_id() == region_id {
            true
        } else {
            self.inner_brain_regions.contains_key(region_id)
        }
    }

    /// Returns the number of brain regions, which is the number of inner regions plus the 1 root region
    pub fn total_brain_region_count(&self) -> usize { // Not quantized
        1 + self.inner_brain_regions.len()
    }

    /// Gets the cortical area by identifier if it exists
    pub fn get_cortical_area(
        &self,
        cortical_identifier: &CorticalIdentifier,
    ) -> Option<&CorticalAreaContainer<FIQ, Density::NeurogenesisTag<FIQ>>> {
        self.cortical_areas.get(cortical_identifier)
    }

    /// Returns true if the given cortical identifier has a cortical area
    pub fn contains_cortical_area_id(&self, cortical_identifier: &CorticalIdentifier) -> bool {
        self.cortical_areas.contains_key(cortical_identifier)
    }

    //endregion
}


// TODO this seems redudant?
pub(in crate::feagi_genome) mod sealed {
    use crate::feagi_genome::basis::cortical_area::{CSTNeurogenesisTag, CorticalTypedEnum, CorticalTypedGenerator, CorticalTypedStorageOrGenerator};
    use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapperEnum;
    use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
    use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticQuantEnum;
    use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::{SMV2VInternalDataTag, SMVoxelToVoxelSynaptogenesisPropertiesTag};
    use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::storage::{VoxelToVoxelSynaptogenesisStorage};
    use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::{
        VoxelToVoxelSynaptogenesis, VoxelToVoxelSynaptogenesisStorageOrGenerator, VoxelToVoxelSynaptogenesisValidationError,
    };
    use serde::de::DeserializeOwned;
    use serde::Serialize;
    use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::{NMNeurogenesisGeneratorTag, NMNeurogenesisStorageOrGeneratorTag};
    use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::NMNeurogenesisTagType;
    use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
    use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::SMV2VData;
    use crate::feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::payload_tag::{SMVoxelToVoxelSynaptogenesisGeneratorTag, SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag, SynaptogenesisTag};

    /// Stored synapse data is of another model than its entry, or not one value per synapse of its rule
    pub struct StoredSynapsesMismatch;

    impl From<VoxelToVoxelSynaptogenesisValidationError> for StoredSynapsesMismatch {
        fn from(_: VoxelToVoxelSynaptogenesisValidationError) -> Self {
            Self
        }
    }

    /// Defines the forms of neurogenesis allowed, as the tag selecting them
    pub trait GenesisDensity {
        type NeurogenesisTag<FIQ: FeagiIndexQuantization>: NMNeurogenesisTagType<FIQ>;
        type SynaptogenesisTag<FIQ: FeagiIndexQuantization>: SynaptogenesisTag<FIQ>;
        /// What a genome file saves of a mapping entry besides its rule, layouts and properties
        type SavedSynapses: Serialize + DeserializeOwned;

        fn copy_neurogenesis<FIQ: FeagiIndexQuantization>(
            neurogenesis: &CorticalTypedEnum<CSTNeurogenesisTag<Self::NeurogenesisTag<FIQ>>>,
        ) -> CorticalTypedEnum<CSTNeurogenesisTag<Self::NeurogenesisTag<FIQ>>>;

        /// False if stored neuron data does not have one value per neuron
        fn neurons_match_layout<FIQ: FeagiIndexQuantization>(
            neurogenesis: &CorticalTypedEnum<CSTNeurogenesisTag<Self::NeurogenesisTag<FIQ>>>,
        ) -> bool;

        fn mapper<FIQ: FeagiIndexQuantization>(synaptogenesis: &SMV2VData<Self::SynaptogenesisTag<FIQ>>) -> &ConnectivityRuleMapperEnum<FIQ>;

        fn properties<FIQ: FeagiIndexQuantization>(
            synaptogenesis: &SMV2VData<Self::SynaptogenesisTag<FIQ>>,
        ) -> SMV2VData<SMVoxelToVoxelSynaptogenesisPropertiesTag>;

        fn saved_synapses<FIQ: FeagiIndexQuantization>(synaptogenesis: &SMV2VData<Self::SynaptogenesisTag<FIQ>>) -> Self::SavedSynapses;

        /// The synaptogenesis of a loaded entry. Refuses stored data that does not fit the generator
        fn load_synaptogenesis<FIQ: FeagiIndexQuantization>(
            generator: SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>,
            saved: Self::SavedSynapses,
        ) -> Result<SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>, StoredSynapsesMismatch>;

        /// Converts neurogenesis to the form this density holds. May drop per neuron data
        fn convert_neurogenesis<FIQ: FeagiIndexQuantization>(
            neurogenesis: CorticalTypedStorageOrGenerator<FIQ>,
        ) -> CorticalTypedEnum<CSTNeurogenesisTag<Self::NeurogenesisTag<FIQ>>>;

        /// Converts synaptogenesis to the form this density holds. May drop per synapse data
        fn convert_synaptogenesis<FIQ: FeagiIndexQuantization>(
            synaptogenesis: SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>,
        ) -> SMV2VData<Self::SynaptogenesisTag<FIQ>>;

        /// Holds synaptogenesis as a storage or generator, without converting it
        fn synaptogenesis_into_storage_or_generator<FIQ: FeagiIndexQuantization>(
            synaptogenesis: SMV2VData<Self::SynaptogenesisTag<FIQ>>,
        ) -> SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>;
    }
    
    /// Allows the use of storage or generator types (storage being a full replica but very large in memory)
    pub struct GenesisDensityStorageOrGenerator;
    
    impl GenesisDensity for GenesisDensityStorageOrGenerator {
        type NeurogenesisTag<FIQ: FeagiIndexQuantization> = NMNeurogenesisStorageOrGeneratorTag<FIQ>;
        type SynaptogenesisTag<FIQ: FeagiIndexQuantization> = SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>;
        type SavedSynapses = Option<SMV2VData<SMV2VInternalDataTag>>;

        fn copy_neurogenesis<FIQ: FeagiIndexQuantization>(neurogenesis: &CorticalTypedStorageOrGenerator<FIQ>) -> CorticalTypedStorageOrGenerator<FIQ> {
            neurogenesis.clone()
        }

        fn neurons_match_layout<FIQ: FeagiIndexQuantization>(neurogenesis: &CorticalTypedStorageOrGenerator<FIQ>) -> bool {
            neurogenesis.stored_neurons_match_layout()
        }

        fn mapper<FIQ: FeagiIndexQuantization>(
            synaptogenesis: &SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>,
        ) -> &ConnectivityRuleMapperEnum<FIQ> {
            match synaptogenesis {
                SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(v)) => v.connectivity_rule(),
                SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(v)) => v.connectivity_rule(),
            }
        }

        fn properties<FIQ: FeagiIndexQuantization>(
            synaptogenesis: &SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>,
        ) -> SMV2VData<SMVoxelToVoxelSynaptogenesisPropertiesTag> {
            match synaptogenesis {
                SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(v)) => {
                    SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(v.axon_bundle_properties().clone()))
                }
                SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(v)) => {
                    SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(v.axon_bundle_properties().clone()))
                }
            }
        }

        fn saved_synapses<FIQ: FeagiIndexQuantization>(
            synaptogenesis: &SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>,
        ) -> Self::SavedSynapses {
            use VoxelToVoxelSynaptogenesisStorageOrGenerator::{Generator, Storage};
            match synaptogenesis {
                SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(v)) => match v {
                    Generator(_) => None,
                    Storage(storage) => Some(SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(storage.copy_internal_data()))),
                },
                SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(v)) => match v {
                    Generator(_) => None,
                    Storage(storage) => Some(SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(storage.copy_internal_data()))),
                },
            }
        }

        fn load_synaptogenesis<FIQ: FeagiIndexQuantization>(
            generator: SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>,
            saved: Self::SavedSynapses,
        ) -> Result<SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>, StoredSynapsesMismatch> {
            let Some(saved) = saved else {
                return Ok(generator.into());
            };
            match (generator, saved) {
                (SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(generator)), SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(data))) => {
                    let storage = VoxelToVoxelSynaptogenesisStorage::from_generator(&generator, data)?;
                    Ok(SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(VoxelToVoxelSynaptogenesisStorageOrGenerator::Storage(storage))))
                }
                (SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(generator)), SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(data))) => {
                    let storage = VoxelToVoxelSynaptogenesisStorage::from_generator(&generator, data)?;
                    Ok(SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(VoxelToVoxelSynaptogenesisStorageOrGenerator::Storage(storage))))
                }
                (SMV2VData::Multiplier(_), SMV2VData::Plastic(_)) | (SMV2VData::Plastic(_), SMV2VData::Multiplier(_)) => Err(StoredSynapsesMismatch),
            }
        }

        fn convert_neurogenesis<FIQ: FeagiIndexQuantization>(neurogenesis: CorticalTypedStorageOrGenerator<FIQ>) -> CorticalTypedStorageOrGenerator<FIQ> {
            neurogenesis
        }

        fn convert_synaptogenesis<FIQ: FeagiIndexQuantization>(
            synaptogenesis: SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>,
        ) -> SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>> {
            synaptogenesis
        }

        fn synaptogenesis_into_storage_or_generator<FIQ: FeagiIndexQuantization>(
            synaptogenesis: SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>,
        ) -> SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>> {
            synaptogenesis
        }
    }

    /// Allows only the use of generator representations, which recreates data from parameters but
    /// is less memory intensive
    pub struct GenesisDensityGeneratorOnly;

    impl GenesisDensity for GenesisDensityGeneratorOnly {
        type NeurogenesisTag<FIQ: FeagiIndexQuantization> = NMNeurogenesisGeneratorTag<FIQ>;
        type SynaptogenesisTag<FIQ: FeagiIndexQuantization> = SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>;
        type SavedSynapses = ();

        fn copy_neurogenesis<FIQ: FeagiIndexQuantization>(neurogenesis: &CorticalTypedGenerator<FIQ>) -> CorticalTypedGenerator<FIQ> {
            neurogenesis.clone()
        }

        fn neurons_match_layout<FIQ: FeagiIndexQuantization>(_: &CorticalTypedGenerator<FIQ>) -> bool {
            true
        }

        fn mapper<FIQ: FeagiIndexQuantization>(
            synaptogenesis: &SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>,
        ) -> &ConnectivityRuleMapperEnum<FIQ> {
            match synaptogenesis {
                SMV2VData::Multiplier(SMV2VMultiplierQuantEnum::Float32(v)) => v.connectivity_rule(),
                SMV2VData::Plastic(SMV2VPlasticQuantEnum::Float32(v)) => v.connectivity_rule(),
            }
        }

        fn properties<FIQ: FeagiIndexQuantization>(
            synaptogenesis: &SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>,
        ) -> SMV2VData<SMVoxelToVoxelSynaptogenesisPropertiesTag> {
            synaptogenesis.copy_properties()
        }

        fn saved_synapses<FIQ: FeagiIndexQuantization>(_: &SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>) {}

        fn load_synaptogenesis<FIQ: FeagiIndexQuantization>(
            generator: SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>,
            _: (),
        ) -> Result<SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>, StoredSynapsesMismatch> {
            Ok(generator.into())
        }

        fn convert_neurogenesis<FIQ: FeagiIndexQuantization>(neurogenesis: CorticalTypedStorageOrGenerator<FIQ>) -> CorticalTypedGenerator<FIQ> {
            neurogenesis.copy_neurogenesis_as_generator()
        }

        fn convert_synaptogenesis<FIQ: FeagiIndexQuantization>(
            synaptogenesis: SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>>,
        ) -> SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>> {
            synaptogenesis.into_generator()
        }

        fn synaptogenesis_into_storage_or_generator<FIQ: FeagiIndexQuantization>(
            synaptogenesis: SMV2VData<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>,
        ) -> SMV2VData<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>> {
            synaptogenesis.into()
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::feagi_genome::basis::brain_region::BrainRegionID;
    use crate::feagi_genome::data::containers::GenomeObjectMetadata;
    use crate::feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder};
    use crate::basis::target_frequency::TargetFrequency;
    use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;

    type Fiq = FeagiIndexQuantizationLegacy;

    #[test]
    fn a_region_below_a_missing_parent_is_named_as_unreachable() {
        let mut builder = GenomeBuilder::<Fiq>::init_void(
            GenomeObjectMetadata::new("Root".to_string(), String::new()),
            TargetFrequency::new_from_frequency(30.0).unwrap(),
            BrainRegionIDBuilder::default(),
        );
        let root = *builder.get_root_region_id();
        let outer = builder.add_brain_region(GenomeObjectMetadata::new("Outer".to_string(), String::new()), Default::default(), root, BrainRegionIDBuilder::default()).unwrap();
        let inner = builder.add_brain_region(GenomeObjectMetadata::new("Inner".to_string(), String::new()), Default::default(), outer, BrainRegionIDBuilder::default()).unwrap();
        let mut genome = builder.export_as_storage_genome_lite();

        fn all(genome: &GenomeStorageLite<Fiq>) -> Vec<((), &BrainRegionID, &BrainRegionContainer<BrainRegionHierarchyContextInner>)> {
            genome.inner_brain_regions.iter().map(|(id, region)| ((), id, region)).collect()
        }
        let root_id = *genome.get_root_brain_region_id();
        let ordered = GenomeStorageLite::<Fiq>::inner_regions_parents_first(&root_id, all(&genome)).unwrap();
        assert_eq!(ordered.len(), 2);
        assert_eq!(ordered[1].1, &inner);

        genome.inner_brain_regions.retain(|id, _| *id == inner);
        assert_eq!(GenomeStorageLite::<Fiq>::inner_regions_parents_first(&root_id, all(&genome)).err(), Some(inner));
    }
}
