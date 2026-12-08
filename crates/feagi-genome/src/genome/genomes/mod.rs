
pub mod designer;
pub mod storage;

use crate::basis::brain_region::{BrainRegionAncestryID, BrainRegionID, InnerBrainRegionID};
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::genome::containers::brain_region::{
    BrainRegionContainer, BrainRegionContainerRef, BrainRegionContainerRefMut, BrainRegionGenomeContext, BrainRegionHierarchyContextInner,
    BrainRegionHierarchyContextRoot,
};
use crate::genome::containers::cortical_area::{CorticalAreaContainer, GenomeCorticalAreaContext, NeuroGenesisContext};
use crate::genome::containers::{GenomeObjectMetadata, GenomeObjectPositioning};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use serde::{Serialize};
use std::collections::HashMap;
use crate::basis::connectivity_rule::{ConnectivityRuleIdentifierEnum, InnateConnectivityRuleType, UserDefinedConnectivityRuleEnum, UserDefinedConnectivityRuleID};
use crate::basis::connectivity_rule::voxel_to_voxel::all_to_all::ConnectivityRuleVoxelAllToAll;
use crate::basis::connectivity_rule::voxel_to_voxel::ConnectivityRuleVoxelIdentifierEnum;

/// Allows access to internal data states of a Genome Implementation
pub trait Genome<FIQ: FeagiIndexQuantization>: GenomeInternal<FIQ> {

    //region Brain Region

    fn get_root_brain_region(&self) -> &(BrainRegionContainer<BrainRegionHierarchyContextRoot>, Self::BrainRegionContext);

    fn get_inner_brain_regions(
        &self,
    ) -> &HashMap<InnerBrainRegionID, (BrainRegionContainer<BrainRegionHierarchyContextInner>, Self::BrainRegionContext)>;

    //region Defined
    /// Returns the brain region ref for an inner region by id
    fn get_brain_region_inner(
        &self,
        region_id: &InnerBrainRegionID,
    ) -> Option<&(BrainRegionContainer<BrainRegionHierarchyContextInner>, Self::BrainRegionContext)> {
        self.get_inner_brain_regions().get(region_id)
    }

    /// Returns true if the given brain region ID is contained by the genome (root or inner)
    fn contains_brain_region_id(&self, region_id: &BrainRegionID) -> bool {
        if self.get_root_brain_region().0.get_root_id() == region_id {
            true
        } else {
            let id = region_id.clone(); // TODO BAD! we should do some pointer stuff instead
            let id = id.into();
            self.get_inner_brain_regions().contains_key(&id)
        }
    }

    /// Returns the brain region ref for a root or inner region by id
    fn get_brain_region_any(&self, region_id: &BrainRegionID) -> Option<(BrainRegionContainerRef<'_>, &Self::BrainRegionContext)> {
        let (root, root_context) = self.get_root_brain_region();
        if root.get_root_id() == region_id {
            return Some((BrainRegionContainerRef::Root(root), root_context));
        }
        let id = region_id.clone(); // TODO BAD! we should do some pointer stuff instead
        let id = id.into();
        self.get_inner_brain_regions()
            .get(&id)
            .map(|(inner, inner_context)| (BrainRegionContainerRef::Inner(inner), inner_context))
    }

    //endregion

    //endregion

    //region Cortical Area

    fn get_cortical_areas(&self) -> &HashMap<CorticalIdentifier, (CorticalAreaContainer<FIQ, Self::NeuroGenesisContext>, Self::CorticalAreaContext)>;

    //region Defined
    /// Returns true if the given cortical identifier has a cortical area
    fn contains_cortical_area_id(&self, cortical_identifier: &CorticalIdentifier) -> bool {
        self.get_cortical_areas().contains_key(cortical_identifier)
    }

    /// Gets the cortical area by identifier if it exists
    fn get_cortical_area(
        &self,
        cortical_identifier: &CorticalIdentifier,
    ) -> Option<&(CorticalAreaContainer<FIQ, Self::NeuroGenesisContext>, Self::CorticalAreaContext)> {
        self.get_cortical_areas().get(cortical_identifier)
    }

    //endregion

    //endregion

    //region Connectivity Rules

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

    fn get_root_brain_region_mut(&mut self) -> &mut (BrainRegionContainer<BrainRegionHierarchyContextRoot>, Self::BrainRegionContext);

    fn get_inner_brain_regions_mut(
        &mut self,
    ) -> &mut HashMap<InnerBrainRegionID, (BrainRegionContainer<BrainRegionHierarchyContextInner>, Self::BrainRegionContext)>;

    /// Returns the brain region ref for a root or inner region by id
    fn get_brain_region_any_mut(&mut self, region_id: &BrainRegionID) -> Option<(BrainRegionContainerRefMut<'_>, &mut Self::BrainRegionContext)> {
        if self.get_root_brain_region_mut().0.get_root_id() == region_id {
            let (root, root_context) = self.get_root_brain_region_mut();
            return Some((BrainRegionContainerRefMut::Root(root), root_context));
        }
        let id = region_id.clone(); // TODO BAD! we should do some pointer stuff instead
        let id: InnerBrainRegionID = id.into();
        self.get_inner_brain_regions_mut()
            .get_mut(&id)
            .map(|(inner, inner_context)| (BrainRegionContainerRefMut::Inner(inner), inner_context))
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
        let (_, parent_context) = self.get_brain_region_any_mut(&parent_region).unwrap();
        parent_context.add_region_as_child(new_id.clone()).unwrap();

        let container = BrainRegionContainer::new_inner(ancestor_id, metadata, positioning, parent_region);

        self.get_inner_brain_regions_mut().insert(new_id.clone(), (container, Default::default()));
    }

    //endregion

    //region Cortical Area

    fn get_cortical_areas_mut(
        &mut self,
    ) -> &mut HashMap<CorticalIdentifier, (CorticalAreaContainer<FIQ, Self::NeuroGenesisContext>, Self::CorticalAreaContext)>;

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
        let (_, parent_context) = self.get_brain_region_any_mut(&parent_id).unwrap();

        parent_context.add_area_as_child(cortical_id.clone()).unwrap();

        let container = CorticalAreaContainer::new(metadata, positioning, parent_id, neurogenesis);

        let previous = self.get_cortical_areas_mut().insert(cortical_id, (container, genome_context));
        debug_assert!(previous.is_none());
    }

    //endregion

    //region Connectivity Rules

    fn get_user_defined_connectivity_rules(&self) -> &HashMap<UserDefinedConnectivityRuleID, (GenomeObjectMetadata, UserDefinedConnectivityRuleEnum<FIQ>)>;


    //endregion

    //region Cortical Mappings

    //endregion
}
