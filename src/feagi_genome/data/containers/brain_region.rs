use crate::feagi_genome::basis::brain_region::{BrainRegionAncestryID, BrainRegionID};
use crate::feagi_genome::basis::brain_region_ports::RegionPorts;
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::data::containers::{GenomeObjectMetadata, GenomeObjectPositioning};
use std::collections::HashSet;


//region Hierarchy Context

pub trait BrainRegionHierarchyContext: Clone {
    const IS_ROOT: bool;
}

#[derive(Clone, Debug)]
pub struct BrainRegionHierarchyContextRoot {
    pub root_id: BrainRegionID,
}

impl BrainRegionHierarchyContext for BrainRegionHierarchyContextRoot {
    const IS_ROOT: bool = true;
}

#[derive(Clone, Debug)]
pub struct BrainRegionHierarchyContextInner {
    pub parent_region: BrainRegionID,
    pub positioning: GenomeObjectPositioning,
}

impl BrainRegionHierarchyContext for BrainRegionHierarchyContextInner {
    const IS_ROOT: bool = false;
}

//endregion


/// Methods expected for any container type, all brain regions will have these immut methods
pub trait BrainRegionContainerUniversal {
    fn get_ancestor_id(&self) -> &BrainRegionAncestryID;
    fn get_metadata(&self) -> &GenomeObjectMetadata;
    fn is_root_region(&self) -> bool;
}

/// Methods expected for any mut container type, all brain regions will have these mut methods
pub trait BrainRegionContainerUniversalMut: BrainRegionContainerUniversal {
    fn get_metadata_mut(&mut self) -> &mut GenomeObjectMetadata;
}

//region Container

#[derive(Clone, Debug)]
pub struct BrainRegionContainer<HierarchyContext: BrainRegionHierarchyContext> {
    pub(in crate::feagi_genome) ancestor_id: BrainRegionAncestryID,
    pub(in crate::feagi_genome) metadata: GenomeObjectMetadata,
    pub(in crate::feagi_genome) hierarchy: HierarchyContext,
    pub(in crate::feagi_genome) ports: RegionPorts,
}

impl<HierarchyContext: BrainRegionHierarchyContext> BrainRegionContainer<HierarchyContext> {
    pub fn get_ports(&self) -> &RegionPorts {
        &self.ports
    }
}

impl<HierarchyContext: BrainRegionHierarchyContext> BrainRegionContainerUniversal for BrainRegionContainer<HierarchyContext> {
    fn get_ancestor_id(&self) -> &BrainRegionAncestryID {
        &self.ancestor_id
    }
    fn get_metadata(&self) -> &GenomeObjectMetadata {
        &self.metadata
    }
    fn is_root_region(&self) -> bool {
        HierarchyContext::IS_ROOT
    }
}

impl<HierarchyContext: BrainRegionHierarchyContext> BrainRegionContainerUniversalMut for BrainRegionContainer<HierarchyContext> {
    fn get_metadata_mut(&mut self) -> &mut GenomeObjectMetadata {
        &mut self.metadata
    }
}

impl BrainRegionContainer<BrainRegionHierarchyContextRoot> {
    pub fn new_root(ancestor_id: BrainRegionAncestryID, metadata: GenomeObjectMetadata, root_id: BrainRegionID) -> Self {
        Self {
            ancestor_id,
            metadata,
            hierarchy: BrainRegionHierarchyContextRoot { root_id },
            ports: RegionPorts::default(),
        }
    }

    pub fn get_root_id(&self) -> &BrainRegionID {
        &self.hierarchy.root_id
    }
}

impl BrainRegionContainer<BrainRegionHierarchyContextInner> {
    pub fn new_inner(
        ancestor_id: BrainRegionAncestryID,
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        parent_region: BrainRegionID,
    ) -> Self {
        Self {
            ancestor_id,
            metadata,
            hierarchy: BrainRegionHierarchyContextInner { parent_region, positioning },
            ports: RegionPorts::default(),
        }
    }

    pub fn get_positioning(&self) -> &GenomeObjectPositioning {
        &self.hierarchy.positioning
    }

    pub fn get_positioning_mut(&mut self) -> &mut GenomeObjectPositioning {
        &mut self.hierarchy.positioning
    }
}

//endregion

/*
//region ContainerRef / Mut

pub enum BrainRegionContainerRef<'a> {
    Root(&'a BrainRegionContainer<BrainRegionHierarchyContextRoot>),
    Inner(&'a BrainRegionContainer<BrainRegionHierarchyContextInner>),
}

impl<'a> BrainRegionContainerUniversal for BrainRegionContainerRef<'a> {
    fn get_ancestor_id(&self) -> &BrainRegionAncestryID {
        match self {
            BrainRegionContainerRef::Root(region) => region.get_ancestor_id(),
            BrainRegionContainerRef::Inner(region) => region.get_ancestor_id(),
        }
    }

    fn get_metadata(&self) -> &GenomeObjectMetadata {
        match self {
            BrainRegionContainerRef::Root(region) => region.get_metadata(),
            BrainRegionContainerRef::Inner(region) => region.get_metadata(),
        }
    }

    fn is_root_region(&self) -> bool {
        match self {
            BrainRegionContainerRef::Root(_) => true,
            BrainRegionContainerRef::Inner(_) => false,
        }
    }
}

pub enum BrainRegionContainerRefMut<'a> {
    Root(&'a mut BrainRegionContainer<BrainRegionHierarchyContextRoot>),
    Inner(&'a mut BrainRegionContainer<BrainRegionHierarchyContextInner>),
}

impl<'a> BrainRegionContainerUniversal for BrainRegionContainerRefMut<'a> {
    fn get_ancestor_id(&self) -> &BrainRegionAncestryID {
        match self {
            BrainRegionContainerRefMut::Root(region) => region.get_ancestor_id(),
            BrainRegionContainerRefMut::Inner(region) => region.get_ancestor_id(),
        }
    }

    fn get_metadata(&self) -> &GenomeObjectMetadata {
        match self {
            BrainRegionContainerRefMut::Root(region) => region.get_metadata(),
            BrainRegionContainerRefMut::Inner(region) => region.get_metadata(),
        }
    }

    fn is_root_region(&self) -> bool {
        match self {
            BrainRegionContainerRefMut::Root(_) => true,
            BrainRegionContainerRefMut::Inner(_) => false,
        }
    }
}

impl<'a> BrainRegionContainerUniversalMut for BrainRegionContainerRefMut<'a> {
    fn get_metadata_mut(&mut self) -> &mut GenomeObjectMetadata {
        match self {
            BrainRegionContainerRefMut::Root(region) => region.get_metadata_mut(),
            BrainRegionContainerRefMut::Inner(region) => region.get_metadata_mut(),
        }
    }
}
//endregion


 */