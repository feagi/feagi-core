use crate::basis::brain_region::{BrainRegionAncestryID, BrainRegionID, InnerBrainRegionID};
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::genome::genome_object::{GenomeObjectMetadata, GenomeObjectPositioning};
use crate::genome::genomes::brain_region::{
    BrainRegionContainer, BrainRegionContainerRef, BrainRegionContainerRefMut, BrainRegionContainerUniversalMut, BrainRegionGenomeContext,
    BrainRegionHierarchyContextInner, BrainRegionHierarchyContextRoot,
};
use crate::genome::genomes::cortical_area::{CorticalAreaContainer, GenomeCorticalAreaContext, NeuroGenesisContext};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub mod brain_region;
pub mod cortical_area;
pub mod designer;

/// Allows access to internal data states of a Genome Implementation
pub trait Genome<FIQ: FeagiIndexQuantization>: GenomeInternal<FIQ> {
    
    //region Brain Region

    fn get_root_brain_region(&self) -> &BrainRegionContainer<Self::BrainRegionContext, BrainRegionHierarchyContextRoot>;

    fn get_inner_brain_regions(
        &self,
    ) -> &HashMap<InnerBrainRegionID, BrainRegionContainer<Self::BrainRegionContext, BrainRegionHierarchyContextInner>>;

    /// Returns the brain region ref for an inner region by id
    fn get_brain_region_inner(
        &self,
        region_id: &InnerBrainRegionID,
    ) -> Option<&BrainRegionContainer<Self::BrainRegionContext, BrainRegionHierarchyContextInner>> {
        self.get_inner_brain_regions().get(region_id)
    }

    /// Returns true if the given brain region ID is contained by the genome (root or inner)
    fn contains_brain_region_id(&self, region_id: &BrainRegionID) -> bool {
        if self.get_root_brain_region().get_root_id() == region_id {
            true
        } else {
            let id = region_id.clone(); // TODO BAD! we should do some pointer stuff instead
            let id = id.into();
            self.get_inner_brain_regions().contains_key(&id)
        }
    }

    /// Returns the brain region ref for a root or inner region by id
    fn get_brain_region_any(&self, region_id: &BrainRegionID) -> Option<BrainRegionContainerRef<Self::BrainRegionContext>> {
        if self.get_root_brain_region().get_root_id() == region_id {
            return Some(BrainRegionContainerRef::Root(&self.get_root_brain_region()));
        }
        let id = region_id.clone(); // TODO BAD! we should do some pointer stuff instead
        let id = id.into();
        if let Some(inner) = self.get_inner_brain_regions().get(&id) {
            Some(BrainRegionContainerRef::Inner(inner))
        } else {
            None
        }
    }

    //endregion

    //region Cortical Area

    fn get_cortical_areas(&self) -> &HashMap<CorticalIdentifier, CorticalAreaContainer<FIQ, Self::CorticalAreaContext, Self::NeuroGenesisContext>>;

    /// Returns true if the given cortical identifier has a cortical area
    fn contains_cortical_area_id(&self, cortical_identifier: &CorticalIdentifier) -> bool {
        self.get_cortical_areas().contains_key(cortical_identifier)
    }

    /// Gets the cortical area by identifier if it exists
    fn get_cortical_area(
        &self,
        cortical_identifier: &CorticalIdentifier,
    ) -> Option<&CorticalAreaContainer<FIQ, Self::CorticalAreaContext, Self::NeuroGenesisContext>> {
        self.get_cortical_areas().get(cortical_identifier)
    }

    //endregion

    //region Connectivity Rules
    
    //endregion
    
    //region Cortical Mappings
    
    //endregion
}

/// Allows direct modification to genome structures that are accompanied by connectome level
/// changes. Since this often needs per implementation handling (including verification) this
/// must not be public. From outside the crate, these types of changes should only be done by
/// something that does verification first
pub(crate) trait GenomeInternal<FIQ: FeagiIndexQuantization> {

    /// Specific Genome implementations of a brain region
    type BrainRegionContext: BrainRegionGenomeContext;
    /// Specific Genome implementations of a cortical area
    type CorticalAreaContext: GenomeCorticalAreaContext;
    /// What type of neurogenesis is stored per cortical area (storage, Generator, or Either)
    type NeuroGenesisContext: NeuroGenesisContext<FIQ>;

    //region Brain Region

    fn get_root_brain_region_mut(&mut self) -> &mut BrainRegionContainer<Self::BrainRegionContext, BrainRegionHierarchyContextRoot>;

    fn get_inner_brain_regions_mut(
        &mut self,
    ) -> &mut HashMap<InnerBrainRegionID, BrainRegionContainer<Self::BrainRegionContext, BrainRegionHierarchyContextInner>>;

    /// Returns the brain region ref for a root or inner region by id
    fn get_brain_region_any_mut(&mut self, region_id: &BrainRegionID) -> Option<BrainRegionContainerRefMut<Self::BrainRegionContext>> {
        if self.get_root_brain_region_mut().get_root_id() == region_id {
            return Some(BrainRegionContainerRefMut::Root(self.get_root_brain_region_mut()));
        }
        let id = region_id.clone(); // TODO BAD! we should do some pointer stuff instead
        let id: InnerBrainRegionID = id.into();
        if let Some(inner) = self.get_inner_brain_regions_mut().get_mut(&id) {
            Some(BrainRegionContainerRefMut::Inner(inner))
        } else {
            None
        }
    }

    /// Assuming valid parameters, adds a brain region to the genome  
    fn add_new_inner_brain_region_to_genome_unchecked(
        &mut self,
        new_id: InnerBrainRegionID,
        ancestor_id: BrainRegionAncestryID,
        parent_region: BrainRegionID,
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
    ) {
        let mut parent = self.get_brain_region_any_mut(&parent_region).unwrap();
        parent.get_genome_context_mut().add_region_as_child(new_id.clone()).unwrap();

        let container = BrainRegionContainer::new_inner(ancestor_id, metadata, positioning, parent_region);

        self.get_inner_brain_regions_mut().insert(new_id.clone(), container);
    }

    //endregion

    //region Cortical Area

    fn get_cortical_areas_mut(
        &mut self,
    ) -> &mut HashMap<CorticalIdentifier, CorticalAreaContainer<FIQ, Self::CorticalAreaContext, Self::NeuroGenesisContext>>;

    /// assuming valid parameters, adds a cortical area to the genome (does NOT do anything to connectome!)
    fn add_new_cortical_area_to_genome_unchecked(
        &mut self,
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        parent_id: BrainRegionID,
        cortical_id: CorticalIdentifier,
        neurogenesis: Self::NeuroGenesisContext,
        genome_context: Self::CorticalAreaContext,
    ) {
        let mut parent_region = self.get_brain_region_any_mut(&parent_id).unwrap();

        parent_region.get_genome_context_mut().add_area_as_child(cortical_id.clone()).unwrap();

        let container = CorticalAreaContainer::new(metadata, positioning, parent_id, neurogenesis, genome_context);

        self.get_cortical_areas_mut().insert(cortical_id, container).unwrap();
    }

    //endregion

    //region Connectivity Rules

    //endregion

    //region Cortical Mappings

    //endregion
}
