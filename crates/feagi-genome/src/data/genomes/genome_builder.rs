use crate::basis::brain_region::{BrainRegionAncestryID, BrainRegionID};
use crate::basis::cortical_area::cortical_identifiers::{CorticalIdentifier, CorticalIdentifierParseError};
use crate::basis::cortical_area::{CSTNeurogenesisTag, CorticalSubType, CorticalTypedEnum, CorticalTypedSpawningRequest};
use crate::data::containers::brain_region::{
    BrainRegionContainer, BrainRegionContainerUniversal, BrainRegionHierarchyContextInner, BrainRegionHierarchyContextRoot,
};
use crate::data::containers::cortical_area::CorticalAreaContainer;
use crate::data::containers::{GenomeObjectMetadata, GenomeObjectPositioning};
use crate::data::genomes::storage::sealed::{GenesisDensity, GenesisDensityGeneratorOnly};
use crate::data::genomes::storage::GenomeStorage;
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::collections::HashMap;
use feagi_connectome::connectome_basis::neuron_models::model_basis::payload_tag::{NMNeurogenesisGeneratorTag, NMNeurogenesisStorageOrGeneratorTag};
use feagi_connectome::connectome_basis::neuron_models::neuron_models::NMNeurogenesisTagType;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use crate::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{ConnectivityRuleMappingContainerEnum, ConnectivityRuleMapperUserDefined};
use crate::basis::cortical_area::cortical_identifiers::inner::CorticalIdentifierInnerEncoder;
use crate::basis::cortical_area::cortical_identifiers::inner::random_byte_generator::CorticalIDInnerRNGSTD;
use crate::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{ConnectivityRuleIdentifier, UserDefinedConnectivityRuleID};



/// This struct builds genomes. Useful for defining standard launch genomes in code
/// or as an endpoint for a genome migration tool. Start here
#[derive(Debug)]
pub struct GenomeBuilder<FIQ: FeagiIndexQuantization> {
    initial_burst_frequency: TargetFrequency,
    root_region: BrainRegionContainer<BrainRegionHierarchyContextRoot>,
    inner_regions: HashMap<BrainRegionID, BrainRegionContainer<BrainRegionHierarchyContextInner>>,
    cortical_areas: HashMap<CorticalIdentifier, CorticalAreaContainer<FIQ, NMNeurogenesisStorageOrGeneratorTag<FIQ>>>,
    connectivity_rules: HashMap<ConnectivityRuleIdentifier, ConnectivityRuleMappingContainerEnum<FIQ>>,
}

impl<FIQ: FeagiIndexQuantization> GenomeBuilder<FIQ> {
    /// inits with absolutely nothing but the root brain region
    pub fn init_void(
        genome_object_metadata: GenomeObjectMetadata, // root region metadata
        initial_burst_frequency: TargetFrequency,
        id_builder: BrainRegionIDBuilder,
    ) -> Self {
        let (root_region_id, ancestry_id) = id_builder.into_ids();

        let root_region = BrainRegionContainer::new_root(ancestry_id, genome_object_metadata, root_region_id);

        Self {
            initial_burst_frequency,
            root_region,
            inner_regions: HashMap::new(),
            cortical_areas: HashMap::new(),
            connectivity_rules: HashMap::new(),
        }
    }

    // TODO inits with other starting points (essential genome)


    pub fn get_root_region_id(&self) -> &BrainRegionID {
        self.root_region.get_root_id()
    }

    pub fn get_root_ancestry_region_id(&self) -> &BrainRegionAncestryID {
        self.root_region.get_ancestor_id()
    }

    /// Adds a brain region, returning an error if some property is invalid, and if successful, returns the brain region ID generated / given
    pub fn add_brain_region(
        &mut self,
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        parent_region: BrainRegionID,
        ids: BrainRegionIDBuilder,
    ) -> Result<BrainRegionID, GenomeBuilderError> {
        self.verify_parent_id_exists(&parent_region)?;
        let (id, ancestry) = ids.into_ids();
        self.verify_region_id_not_already_used(&id)?;
        _ = self.inner_regions.insert(
            id.clone(),
            BrainRegionContainer::new_inner(ancestry, metadata, positioning, parent_region),
        );
        Ok(id)
    }

    /// Adds a cortical area using a spawning request (same system used by systems like BV).
    /// Depending on the request type, may not be possible to define an explicit cortical ID to spawn
    pub fn add_cortical_area_with_spawning_request(
        &mut self,
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        parent_region: BrainRegionID,
        spawning_request: CorticalTypedSpawningRequest<FIQ>
    ) -> Result<CorticalIdentifier, GenomeBuilderError> {
        self.verify_parent_id_exists(&parent_region)?;
        let cortical_id = spawning_request
            .roll_valid_cortical_identifier(&CorticalIDInnerRNGSTD)
            .map_err(|e| GenomeBuilderError::FailedToParseCorticalIDArguments(e))?;
        self.verify_cortical_id_not_already_used(&cortical_id)?;
        let neurogenesis = spawning_request.export_internal_neurogenesis();
        
        let container = CorticalAreaContainer::new(
            metadata,
            positioning,
            parent_region,
            neurogenesis
        );
        
        _ = self.cortical_areas.insert(
            cortical_id.clone(),
            container
        );
        
        Ok(cortical_id)
    }
    
    // TODO other ways to add cortical area (particuarly one with an explicit ID)

    
    
    /// Adds a connectivity rule for voxel -> voxel mapping entries. If no identifier is given, a random one is generated. Disallows existing names
    pub fn add_mapping_entry_with_typed_parameters<CRM>(&mut self, metadata: GenomeObjectMetadata, parameters: CRM::InitParameters, specific_id: Option<UserDefinedConnectivityRuleID>) -> Result<ConnectivityRuleIdentifier, GenomeBuilderError> 
    where CRM: ConnectivityRuleMapperUserDefined<FIQ> // disallow adding in built in mapping entries
    {
        for (_, container) in &self.connectivity_rules {
            if container.get_name() == &metadata.name {
                return Err(GenomeBuilderError::CollidingConnectivityRuleName(metadata.name))
            }
        }

        let id = match specific_id {
            None => {
                CRM::custom_id_to_enum(UserDefinedConnectivityRuleID::new_random())
            }
            Some(id) => {
                CRM::custom_id_to_enum(id)
            }
        };
        self.verify_connectivity_id_not_already_used(&id)?;

        let container = CRM::parameters_into_container_enum(metadata, parameters);

        self.connectivity_rules.insert(id.clone(), container);
        Ok(id)
    }
    
    // TODO maybe allow a non typed version by taking a container directly? We would need to validate its not built-in and that the types match

    pub fn export_as_storage_genome_lite(self) -> GenomeStorage<FIQ, GenesisDensityGeneratorOnly> {

        let mut cortical_areas: HashMap<CorticalIdentifier, CorticalAreaContainer<FIQ, NMNeurogenesisGeneratorTag<FIQ>>> = HashMap::new();
        for (cortical_id, area) in self.cortical_areas {
            let container = CorticalAreaContainer::new(
                area.metadata,
                area.positioning,
                area.parent_region,
                area.neurogenesis.copy_neurogenesis_as_generator() // enforce converting the neurogenesis into a lite type
            );

            cortical_areas.insert(cortical_id, container);
        }

        GenomeStorage {
            target_frequency: self.initial_burst_frequency,
            root_brain_region: self.root_region,
            inner_brain_regions: self.inner_regions,
            cortical_areas,
            connectivity_rules: self.connectivity_rules,
        }
    }
    
    
    fn verify_parent_id_exists(&self, id: &BrainRegionID) -> Result<(), GenomeBuilderError> {
        if self.root_region.get_root_id() == id {
            return Ok(());
        }

        if self.inner_regions.contains_key(id) {
            return Ok(());
        }
        Err(GenomeBuilderError::NonexistentParentBrainRegionID(id.clone()))
    }

    fn verify_region_id_not_already_used(&self, id: &BrainRegionID) -> Result<(), GenomeBuilderError> {
        if self.root_region.get_root_id() == id {
            return Err(GenomeBuilderError::CollidingBrainRegionID(id.clone()));
        }

        if self.inner_regions.contains_key(id) {
            return Err(GenomeBuilderError::CollidingBrainRegionID(id.clone()));
        }
        Ok(())
    }

    fn verify_cortical_id_not_already_used(&self, id: &CorticalIdentifier) -> Result<(), GenomeBuilderError> {
        if self.cortical_areas.contains_key(id) {
            return Err(GenomeBuilderError::CollidingCorticalID(id.clone()))
        }
        Ok(())
    }
    
    fn verify_connectivity_id_not_already_used(&self, id: &ConnectivityRuleIdentifier) -> Result<(), GenomeBuilderError> {
        if self.connectivity_rules.contains_key(id) {
            return Err(GenomeBuilderError::CollidingConnectivityRuleID(id.clone()))
        }
        Ok(())
    }
}

#[derive(Debug, thiserror::Error)] // TODO add clone, serde, hash, partial eq support
pub enum GenomeBuilderError {
    #[error("Parent Brain Region ID {0} is not valid as it is not in this genome!")]
    NonexistentParentBrainRegionID(BrainRegionID),
    #[error("Cannot add brain region with ID {0} as a region with this ID already exists!")]
    CollidingBrainRegionID(BrainRegionID),
    #[error("Failed to create a cortical ID from the given arguments! {0}")]
    FailedToParseCorticalIDArguments(#[from] CorticalIdentifierParseError),
    #[error("Cortical area of ID {0} already exists and cannot be added again!")]
    CollidingCorticalID(CorticalIdentifier),
    #[error("Connectivity Rule ID {0} already exists and cannot be added again!")]
    CollidingConnectivityRuleID(ConnectivityRuleIdentifier),
    #[error("Connectivity Rule Name {0} already exists and cannot be allowed again due to legacy constraints!!")]
    CollidingConnectivityRuleName(String),
}

// TODO move this?

#[derive(Clone, Debug, Default)]
pub enum BrainRegionIDBuilder {
    /// Randomize the region ID and the ancestry ID separately
    RandomizeBothSeparately,
    /// Randomize both to the same UUID
    #[default]
    RandomizeBothSame,
    /// define a specific Ancestry ID, but randomize the region ID itself
    SpecificAncestry(BrainRegionAncestryID),
    /// Define a specific brain region ID and an ancestry ID
    Specific(BrainRegionID, BrainRegionAncestryID),
}

impl BrainRegionIDBuilder {
    pub fn into_ids(self) -> (BrainRegionID, BrainRegionAncestryID) {
        match self {
            BrainRegionIDBuilder::RandomizeBothSeparately => (BrainRegionID::new_now(), BrainRegionAncestryID::new_now()),
            BrainRegionIDBuilder::RandomizeBothSame => {
                let id = BrainRegionID::new_now();
                (id.clone(), id.into())
            }
            BrainRegionIDBuilder::SpecificAncestry(ancestry) => (BrainRegionID::new_now(), ancestry),
            BrainRegionIDBuilder::Specific(id, ancestry) => (id, ancestry),
        }
    }
}
