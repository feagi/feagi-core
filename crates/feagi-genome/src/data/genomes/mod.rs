
pub(crate) mod designer;
pub mod storage;

use crate::basis::brain_region::BrainRegionID;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::data::containers::brain_region::{
    BrainRegionContainer, BrainRegionHierarchyContextInner,
    BrainRegionHierarchyContextRoot,
};
use crate::data::containers::cortical_area::{CorticalAreaContainer};
use crate::data::containers::ContainerWithContext;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::collections::HashMap;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::NMNeurogenesisTagType;
use crate::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::{ConnectivityRuleContainerEnum, ConnectivityRuleIdentifier};

/// Allows access to internal data states of a Genome Implementation
pub trait Genome<FIQ: FeagiIndexQuantization>: {
    /// Specific Genome implementations of a brain region
    type BrainRegionContext;
    /// Specific Genome implementations of a connectivity rule
    type ConnectivityRuleContext;
    /// Specific Genome implementations of a cortical area
    type CorticalAreaContext;
    /// Tag selecting what form of neurogenesis is stored per cortical area (storage, generator, or either)
    type NeurogenesisTag: NMNeurogenesisTagType<FIQ>;
    
    //region Brain Region

    fn get_root_brain_region(&self) -> &ContainerWithContext<
        BrainRegionContainer<BrainRegionHierarchyContextRoot>,
        Self::BrainRegionContext
    >;

    fn get_inner_brain_regions(
        &self,
    ) -> &HashMap<
        BrainRegionID,
        ContainerWithContext<
            BrainRegionContainer<BrainRegionHierarchyContextInner>,
            Self::BrainRegionContext>
    >;

    //region Defined

    fn get_root_brain_region_id(&self) -> &BrainRegionID {
        &self.get_root_brain_region().base_data.hierarchy.root_id
    }

    /// Returns None if the brain region is not found at all. Returns true if the id is of the
    /// root, otherwise returns false
    fn is_root_region_id(&self, region_id: &BrainRegionID) -> Option<bool> {
        if self.get_root_brain_region().base_data.get_root_id() == region_id {
            Some(true)
        } else {
            if self.get_inner_brain_regions().contains_key(&region_id) {
                Some(false)
            } else {
                None
            }
        }
    }
    
    /// Returns the brain region ref for an inner region by id
    fn get_inner_brain_region(
        &self,
        region_id: &BrainRegionID,
    ) -> Option<&ContainerWithContext<
        BrainRegionContainer<BrainRegionHierarchyContextInner>,
        Self::BrainRegionContext
    >>
    {
        self.get_inner_brain_regions().get(region_id)
    }

    // TODO redudant by is_root_region_id
    /// Returns true if the given brain region ID is contained by the genome (root or inner)
    fn contains_brain_region_id(
        &self,
        region_id: &BrainRegionID) -> bool 
    {
        if self.get_root_brain_region().base_data.get_root_id() == region_id {
            true
        } else {
            self.get_inner_brain_regions().contains_key(&region_id)
        }
    }
    
    /// Returns the number of brain regions, which is the number of inner regions plus the 1 root region
    fn total_brain_region_count(&self) -> usize { // Not quantized
        1 + self.get_inner_brain_regions().len()
    }
    
    //endregion

    //endregion

    //region Cortical Area
    
    fn get_cortical_areas(&self) -> &HashMap<
        CorticalIdentifier,
        ContainerWithContext<
            CorticalAreaContainer<FIQ, Self::NeurogenesisTag>,
            Self::CorticalAreaContext
        >>;

    //region Defined

    /// Gets the cortical area by identifier if it exists
    fn get_cortical_area(
        &self,
        cortical_identifier: &CorticalIdentifier,
    ) -> Option<
        &ContainerWithContext<
            CorticalAreaContainer<FIQ, Self::NeurogenesisTag>, 
            Self::CorticalAreaContext
        >> 
    { 
        self.get_cortical_areas().get(cortical_identifier) 
    }
    
    /// Returns true if the given cortical identifier has a cortical area
    fn contains_cortical_area_id(&self, cortical_identifier: &CorticalIdentifier) -> bool {
        self.get_cortical_areas().contains_key(cortical_identifier)
    }



    //endregion

    //endregion

    //region Connectivity Rules

    fn get_connectivity_rules(&self) -> &HashMap<ConnectivityRuleIdentifier, (ConnectivityRuleContainerEnum<FIQ>, Self::ConnectivityRuleContext)>;
    
    //region Default Defined
    
    fn get_connectivity_rule(&self, rule_id: &ConnectivityRuleIdentifier) -> Option<&ConnectivityRuleContainerEnum<FIQ>> {
        self.get_connectivity_rules().get(rule_id).map(|with_context| &with_context.0)
    }
    
    // These name ones exist since Legacy BV doesnt use IDs, it uses names, so this is quite common
    
    // Yes this isnt efficient, but this will do for now as its temporary
    fn get_connectivity_rule_by_name(&self, rule_name: &String) -> Option<&ConnectivityRuleContainerEnum<FIQ>> {
        for (container, context) in self.get_connectivity_rules().values() {
            if &container.get_metadata().name == rule_name {
                return Some(container)
            } 
        };
        None
    }
    
    //endregion
    
    /*
    /// Get the metadata of a connectivity rule
    fn get_connectivity_rule_metadata(
        &self,
        connectivity_identifier: &ConnectivityRuleIdentifierEnum,
    ) -> Option<&GenomeObjectMetadata> {

        fn return_id<'a, FIQ: FeagiIndexQuantization>(
            id: &UserDefinedConnectivityRuleID,
            map: &'a HashMap<UserDefinedConnectivityRuleID, (GenomeObjectMetadata, UserDefinedConnectivityRuleEnum<FIQ>)>
        ) -> Option<&'a GenomeObjectMetadata> {
            if let Some(a) = map.get(id) {
                Some(&(&a).0)
            } else {
                None
            }
        }

        // TODO debug assertion checks to enforce typing

        match connectivity_identifier {
            ConnectivityRuleIdentifierEnum::VoxelToVoxel(v2v) => {
                match v2v {
                    ConnectivityRuleVoxelIdentifierEnum::AllToAll => Some(&ConnectivityRuleVoxelAllToAll::get_metadata()),
                    ConnectivityRuleVoxelIdentifierEnum::AllToVoxel(id) => return_id(id, &self.get_user_defined_connectivity_rules()),
                    ConnectivityRuleVoxelIdentifierEnum::SingleVoxel(id) => return_id(id, &self.get_user_defined_connectivity_rules()),
                    ConnectivityRuleVoxelIdentifierEnum::VoxelToAll(id) => return_id(id, &self.get_user_defined_connectivity_rules()),
                }
            }
        }



    }

     */

    //endregion

    //region Cortical Mappings

    //endregion
}

