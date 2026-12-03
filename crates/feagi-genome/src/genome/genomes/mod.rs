use std::collections::{HashMap, HashSet};
use serde::{Deserialize, Serialize};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::brain_region::{BrainRegionAncestryID, BrainRegionID};
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::genome::genome_object::{GenomeObjectMetadata, GenomeObjectPositioning};
use crate::genome::genomes::brain_region::{BrainRegionGenomeContext, BrainRegionContainer, BrainRegionContainerRef, BrainRegionHierarchyContextRoot, BrainRegionSet, BrainRegionSetError, BrainRegionHierarchyContextInner, BrainRegionContainerRefMut};
use crate::genome::genomes::cortical_area::{CorticalAreaContainer, CorticalAreaSet, GenomeCorticalAreaContext, StoredNeuronDataContext};

pub mod designer;
pub mod brain_region;
pub mod cortical_area;


/// Allows access to internal data states of a Genome Implementation
pub trait GenomePublicInterface<FIQ: FeagiIndexQuantization>: GenomeInternalInterface<FIQ> {

    fn get_root_brain_region(&self) -> &BrainRegionContainer<Self::BrainRegionContext, BrainRegionHierarchyContextRoot>;

    fn get_inner_brain_regions(&self) -> &HashMap<BrainRegionID, BrainRegionContainer<Self::BrainRegionContext, BrainRegionHierarchyContextInner>>;

    fn get_cortical_areas(&self) -> &HashMap<CorticalIdentifier, CorticalAreaContainer<FIQ, Self::CorticalAreaContext, Self::StoredNeuronDataContext>>;

    // TODO

    //fn get_connectivity_rules(&self) -> Result<(), ()>;

    //fn get_cortical_mapping(&self) -> Result<(), ()>;

    //fn get_mapping_entry(&self) -> Result<(), ()>;

    //fn get_brain_region_ids_contained_by_region(&self) -> &HashSet<BrainRegionID>;

    //fn get_area_ids_contained_by_region(&self) -> &HashSet<CorticalIdentifier>;

    //region default impls

    //region BrainRegion

    /// Returns true if the given brain region ID is contained by the genome
    fn contains_brain_region_id(&self, region_id: &BrainRegionID) -> bool {
        if self.get_root_brain_region().get_root_id() == region_id {
            true
        } else {
            self.get_inner_brain_regions().contains_key(region_id)
        }
    }

    /// Returns the brain region ref for a root or inner region by id
    fn get_brain_region_any(&self, region_id: &BrainRegionID) -> Option<BrainRegionContainerRef<Self::BrainRegionContext>> {
        if self.get_root_brain_region().get_root_id() == region_id {
            return Some(BrainRegionContainerRef::Root(&self.get_root_brain_region()))
        }
        if let Some(inner) = self.get_inner_brain_regions().get(region_id) {
            Some(BrainRegionContainerRef::Inner(inner))
        } else {
            None
        }
    }

    /// Returns the brain region ref for an inner region by id
    fn get_brain_region_inner(&self, region_id: &BrainRegionID) -> Option<&BrainRegionContainer<Self::BrainRegionContext, BrainRegionHierarchyContextInner>> {
        self.get_inner_brain_regions().get(region_id)
    }

    //endregion

    //region Cortical Area

    /// Returns true if the given cortical identifier has a cortical area
    fn contains_cortical_area_id(&self, cortical_identifier: &CorticalIdentifier) -> bool {
        self.get_cortical_areas().contains_key(cortical_identifier)
    }

    /// Gets the cortical area by identifier if it exists
    fn get_cortical_area(&self, cortical_identifier: &CorticalIdentifier) -> Option<&CorticalAreaContainer<FIQ, Self::CorticalAreaContext, Self::StoredNeuronDataContext>> {
        self.get_cortical_areas().get(cortical_identifier)
    }

    //endregion

    //endregion
}

/// Allows direct modification to genome structures that are accompanied by connectome level
/// changes. Since this often needs per implementation handling (including verification) this
/// must not be public. From outside the crate, these types of changes should only be done by
/// an external verifying system such as 'GenomeEditSequence'
pub(crate) trait GenomeInternalInterface<FIQ: FeagiIndexQuantization> {
    /// Specific Genome implementations of a brain region
    type BrainRegionContext: BrainRegionGenomeContext;
    /// Specific Genome implementations of a cortical area
    type CorticalAreaContext: GenomeCorticalAreaContext;
    /// What type of neurogenesis is stored per cortical area (storage, Generator, or Either)
    type StoredNeuronDataContext: StoredNeuronDataContext<FIQ>;

    //region Brain Region

    fn get_root_brain_region_mut(&mut self) -> &mut BrainRegionContainer<Self::BrainRegionContext, BrainRegionHierarchyContextRoot>;

    fn get_inner_brain_regions_mut(&mut self) -> &mut HashMap<BrainRegionID, BrainRegionContainer<Self::BrainRegionContext, BrainRegionHierarchyContextInner>>;
    
    /// assuming valid parameters, adds a brain region
    fn add_new_inner_brain_region(&mut self,
                              ancestor_id: BrainRegionAncestryID,
                              metadata: GenomeObjectMetadata,
                              positioning: GenomeObjectPositioning,
                              parent_region: BrainRegionID,
    ) {
        let new_id = BrainRegionID::new_now(); // assuming odds of collision is nil...
        
        
        let container = BrainRegionContainer::new_inner(
            ancestor_id,
            metadata,
            positioning,
            parent_region.clone(),
        );
    }
    
    //endregion


    fn get_cortical_areas_mut(&mut self) -> &mut HashMap<CorticalIdentifier, CorticalAreaContainer<FIQ, Self::CorticalAreaContext, Self::StoredNeuronDataContext>>;

    // TODO

    //fn get_connectivity_rules_mut(&mut self) -> Result<(), ()>;

    //fn get_cortical_mapping_mut(&mut self) -> Result<(), ()>;

    //fn get_mapping_entry_mut(&mut self) -> Result<(), ()>;



    //region Default Impls

    //region BrainRegion

    /// Returns the brain region ref for a root or inner region by id
    fn get_brain_region_any_mut(&mut self, region_id: &BrainRegionID) -> Option<BrainRegionContainerRefMut<Self::BrainRegionContext>> {
        if self.get_root_brain_region_mut().get_root_id() == region_id {
            return Some(BrainRegionContainerRefMut::Root(self.get_root_brain_region_mut()))
        }
        if let Some(inner) = self.get_inner_brain_regions_mut().get_mut(region_id) {
            Some(BrainRegionContainerRefMut::Inner(inner))
        } else {
            None
        }
    }

    //endregion

    //region Cortical Area

    //endregion



    //endregion

}






/// Something failed reading the Genome
#[derive(Debug, thiserror::Error)]
pub enum GenomeReadError {
    #[error("Given Brain Region Parent is not valid!")]
    InvalidParentRegion,
}

/// An edit request would have resulted in an invalid genome and has been blocked
#[derive(Debug, thiserror::Error)]
pub enum GenomeEditValidationError {
    #[error("Unable to add a brain region ID that already exists! Is something wrong with the RNG?")]
    BrainRegionIDAlreadyExists,
    #[error("Given Parent Brain Region ID does not exist!")]
    ParentBrainRegionIdNotExist,
    #[error("Cortical Area of the same ID is being added twice!")]
    CorticalAreaAlreadyBeingAdded,
}



