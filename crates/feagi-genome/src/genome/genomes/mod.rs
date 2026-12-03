use std::collections::{HashMap, HashSet};
use serde::{Deserialize, Serialize};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::basis::brain_region::{BrainRegionAncestryID, BrainRegionID};
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::genome::genome_object::{GenomeObjectMetadata, GenomeObjectPositioning};
use crate::genome::genomes::brain_region::{BrainRegionGenomeContext, BrainRegionContainer, BrainRegionContainerRef, BrainRegionHierarchyContextRoot, BrainRegionHierarchyContextInner, BrainRegionContainerRefMut, BrainRegionContainerUniversalMut};
use crate::genome::genomes::cortical_area::{CorticalAreaContainer, GenomeCorticalAreaContext, NeuroGenesisContext};

pub mod designer;
pub mod brain_region;
pub mod cortical_area;


/// Allows access to internal data states of a Genome Implementation
pub trait GenomePublicInterface<FIQ: FeagiIndexQuantization>: GenomeInternalInterface<FIQ> {

    //region Brain Region

    fn get_root_brain_region(&self) -> &BrainRegionContainer<Self::BrainRegionContext, BrainRegionHierarchyContextRoot>;

    fn get_inner_brain_regions(&self) -> &HashMap<BrainRegionID, BrainRegionContainer<Self::BrainRegionContext, BrainRegionHierarchyContextInner>>;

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

    fn get_cortical_areas(&self) -> &HashMap<CorticalIdentifier, CorticalAreaContainer<FIQ, Self::CorticalAreaContext, Self::NeuroGenesisContext>>;

    /// Returns true if the given cortical identifier has a cortical area
    fn contains_cortical_area_id(&self, cortical_identifier: &CorticalIdentifier) -> bool {
        self.get_cortical_areas().contains_key(cortical_identifier)
    }

    /// Gets the cortical area by identifier if it exists
    fn get_cortical_area(&self, cortical_identifier: &CorticalIdentifier) -> Option<&CorticalAreaContainer<FIQ, Self::CorticalAreaContext, Self::NeuroGenesisContext>> {
        self.get_cortical_areas().get(cortical_identifier)
    }

    //endregion

    // TODO

    //fn get_connectivity_rules(&self) -> Result<(), ()>;

    //fn get_cortical_mapping(&self) -> Result<(), ()>;

    //fn get_mapping_entry(&self) -> Result<(), ()>;

    //fn get_brain_region_ids_contained_by_region(&self) -> &HashSet<BrainRegionID>;

    //fn get_area_ids_contained_by_region(&self) -> &HashSet<CorticalIdentifier>;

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
    type NeuroGenesisContext: NeuroGenesisContext<FIQ>;

    // TODO expose corruption errors

    //region Brain Region

    fn get_root_brain_region_mut(&mut self) -> &mut BrainRegionContainer<Self::BrainRegionContext, BrainRegionHierarchyContextRoot>;

    fn get_inner_brain_regions_mut(&mut self) -> &mut HashMap<BrainRegionID, BrainRegionContainer<Self::BrainRegionContext, BrainRegionHierarchyContextInner>>;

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

    /// assuming valid parameters, adds a brain region to the genome
    fn add_new_inner_brain_region_to_genome(&mut self,
                                            ancestor_id: BrainRegionAncestryID,
                                            metadata: GenomeObjectMetadata,
                                            positioning: GenomeObjectPositioning,
                                            parent_region: BrainRegionID,
    ) -> BrainRegionID {
        let new_id = BrainRegionID::new_now(); // assuming odds of collision is nil...

        let mut parent = self.get_brain_region_any_mut(&parent_region).unwrap(); // TODO Error Handling
        parent.get_genome_context_mut().add_region_as_child(new_id.clone()).unwrap(); // TODO Error

        let container = BrainRegionContainer::new_inner(
            ancestor_id,
            metadata,
            positioning,
            parent_region,
        );

        self.get_inner_brain_regions_mut().insert(new_id.clone(), container); // TODO Error
        new_id
    }

    //endregion

    //region Cortical Area

    fn get_cortical_areas_mut(&mut self) -> &mut HashMap<CorticalIdentifier, CorticalAreaContainer<FIQ, Self::CorticalAreaContext, Self::NeuroGenesisContext>>;

    /// assuming valid parameters, adds a cortical area to the genome (does NOT do anything to connectome!)
    fn add_new_cortical_area_to_genome(&mut self,
                                       metadata: GenomeObjectMetadata,
                                       positioning: GenomeObjectPositioning,
                                       parent_id: BrainRegionID,
                                       cortical_id: CorticalIdentifier,
                                       neurogenesis: Self::NeuroGenesisContext,
                                       genome_context: Self::CorticalAreaContext,
    ) {

        let mut parent_region = self.get_brain_region_any_mut(&parent_id).unwrap(); // TODO Error Handling

        parent_region.get_genome_context_mut().add_area_as_child(cortical_id.clone()).unwrap(); // TODO Error

        let container = CorticalAreaContainer::new(
            metadata,
            positioning,
            parent_id,
            neurogenesis,
            genome_context
        );

        self.get_cortical_areas_mut().insert(cortical_id, container).unwrap(); // TODO Error
    }

    //endregion

    // TODO

    //fn get_connectivity_rules_mut(&mut self) -> Result<(), ()>;

    //fn get_cortical_mapping_mut(&mut self) -> Result<(), ()>;

    //fn get_mapping_entry_mut(&mut self) -> Result<(), ()>;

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



