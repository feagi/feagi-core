use crate::basis::brain_region::{BrainRegionAncestryID, BrainRegionID};
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::genome::genome_object::{GenomeObjectMetadata, GenomeObjectPositioning};
use std::collections::{HashMap, HashSet};

//region Contexts

//region Genome Context

/// Defines the additional data stored (or not) depending on the type of genome
pub trait BrainRegionGenomeContext: Default {
    /// Adds a given region as a child under this region
    fn add_region_as_child(&mut self, id: BrainRegionID) -> Result<(), BrainRegionGenomeContextError>;

    fn remove_region_as_child(&mut self, id: BrainRegionID) -> Result<(), BrainRegionGenomeContextError>;

    /// Adds a given cortical area as a child under this region
    fn add_area_as_child(&mut self, id: BrainRegionID) -> Result<(), BrainRegionGenomeContextError>;

    fn remove_area_as_child(&mut self, id: BrainRegionID) -> Result<(), BrainRegionGenomeContextError>;
}

/// Some error when modifying specific context data for a brain region. Any error here
/// points to data corruption
#[derive(Debug, thiserror::Error)]
pub enum BrainRegionGenomeContextError {
    #[error("Cannot Add Duplicate Brain Region ID as a child again!")]
    CannotAddDuplicateChildBrainRegionID,
    #[error("Cannot remove non-child Brain Region ID!")]
    CannotRemoveNonChildBrainRegionID,
    #[error("Cannot Add the own ID as a child!")]
    CannotAddSelfAsChild,
    #[error("Cannot Add Duplicate Cortical Area ID as a child again!")]
    CannotAddDuplicateChildCorticalArea,
    #[error("Cannot remove non-child Cortical Area ID!")]
    CannotRemoveNonChildCorticalArea,
}

//region Storage

/// In the case of dense storage, we dont want to store additional data
#[derive(Default, Clone)]
pub struct BrainRegionContextStorage;

impl BrainRegionGenomeContext for BrainRegionContextStorage {
    fn add_region_as_child(&mut self, id: BrainRegionID) -> Result<(), BrainRegionGenomeContextError> {
        todo!()
    }

    fn remove_region_as_child(&mut self, id: BrainRegionID) -> Result<(), BrainRegionGenomeContextError> {
        todo!()
    }

    fn add_area_as_child(&mut self, id: BrainRegionID) -> Result<(), BrainRegionGenomeContextError> {
        todo!()
    }

    fn remove_area_as_child(&mut self, id: BrainRegionID) -> Result<(), BrainRegionGenomeContextError> {
        todo!()
    }
}

//endregion

/// In the case of runtime, we will use memory to offer rapid lookups
#[derive(Default)]
pub struct BrainRegionContextDesigner {
    pub contained_brain_regions: HashSet<BrainRegionID>,
    pub contained_cortical_areas: HashSet<CorticalIdentifier>,
}

impl BrainRegionGenomeContext for BrainRegionContextDesigner {
    fn add_region_as_child(&mut self, id: BrainRegionID) -> Result<(), BrainRegionGenomeContextError> {
        todo!()
    }

    fn remove_region_as_child(&mut self, id: BrainRegionID) -> Result<(), BrainRegionGenomeContextError> {
        todo!()
    }

    fn add_area_as_child(&mut self, id: BrainRegionID) -> Result<(), BrainRegionGenomeContextError> {
        todo!()
    }

    fn remove_area_as_child(&mut self, id: BrainRegionID) -> Result<(), BrainRegionGenomeContextError> {
        todo!()
    }
}

//endregion

//region Hierarchy Context

pub trait BrainRegionHierarchyContext: Clone {
    const IS_ROOT: bool;
}

#[derive(Clone)]
pub struct BrainRegionHierarchyContextRoot {
    pub root_id: BrainRegionID,
}

impl BrainRegionHierarchyContext for BrainRegionHierarchyContextRoot {
    const IS_ROOT: bool = true;
}

#[derive(Clone)]
pub struct BrainRegionHierarchyContextInner {
    pub parent_region: BrainRegionID,
    pub positioning: GenomeObjectPositioning,
}

impl BrainRegionHierarchyContext for BrainRegionHierarchyContextInner {
    const IS_ROOT: bool = false;
}

//endregion

//endregion

//region Data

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

#[derive(Clone)]
pub struct BrainRegionContainer<BrainRegionContext: BrainRegionGenomeContext, HierarchyContext: BrainRegionHierarchyContext> {
    ancestor_id: BrainRegionAncestryID,
    metadata: GenomeObjectMetadata,
    hierarchy: HierarchyContext,
    context: BrainRegionContext,
}

impl<CachingContext: BrainRegionGenomeContext, HierarchyContext: BrainRegionHierarchyContext> BrainRegionContainerUniversal
    for BrainRegionContainer<CachingContext, HierarchyContext>
{
    fn get_ancestor_id(&self) -> &BrainRegionAncestryID {
        &self.ancestor_id
    }
    fn get_metadata(&self) -> &GenomeObjectMetadata {
        &self.metadata
    }
    fn is_root_region(&self) -> bool { HierarchyContext::IS_ROOT }
}

impl<CachingContext: BrainRegionGenomeContext, HierarchyContext: BrainRegionHierarchyContext> BrainRegionContainerUniversalMut
    for BrainRegionContainer<CachingContext, HierarchyContext>
{
    fn get_metadata_mut(&mut self) -> &mut GenomeObjectMetadata {
        &mut self.metadata
    }
}

impl<CachingContext: BrainRegionGenomeContext> BrainRegionContainer<CachingContext, BrainRegionHierarchyContextRoot> {
    pub fn new_root(ancestor_id: BrainRegionAncestryID, metadata: GenomeObjectMetadata, root_id: BrainRegionID) -> Self {
        Self {
            ancestor_id,
            metadata,
            hierarchy: BrainRegionHierarchyContextRoot { root_id },
            context: Default::default(),
        }
    }

    pub fn get_root_id(&self) -> &BrainRegionID {
        &self.hierarchy.root_id
    }
}

impl<CachingContext: BrainRegionGenomeContext> BrainRegionContainer<CachingContext, BrainRegionHierarchyContextInner> {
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
            context: Default::default(),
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

//region ContainerRef / Mut

pub enum BrainRegionContainerRef<'a, CachingContext: BrainRegionGenomeContext> {
    Root(&'a BrainRegionContainer<CachingContext, BrainRegionHierarchyContextRoot>),
    Inner(&'a BrainRegionContainer<CachingContext, BrainRegionHierarchyContextInner>),
}

impl<'a, CachingContext: BrainRegionGenomeContext> BrainRegionContainerUniversal for BrainRegionContainerRef<'a, CachingContext> {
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
            BrainRegionContainerRef::Root(_) => {true}
            BrainRegionContainerRef::Inner(_) => {false}
        }
    }
}

pub enum BrainRegionContainerRefMut<'a, CachingContext: BrainRegionGenomeContext> {
    Root(&'a mut BrainRegionContainer<CachingContext, BrainRegionHierarchyContextRoot>),
    Inner(&'a mut BrainRegionContainer<CachingContext, BrainRegionHierarchyContextInner>),
}

impl<'a, CachingContext: BrainRegionGenomeContext> BrainRegionContainerUniversal for BrainRegionContainerRefMut<'a, CachingContext> {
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
            BrainRegionContainerRefMut::Root(_) => {true}
            BrainRegionContainerRefMut::Inner(_) => {false}
        }
    }
}

impl<'a, CachingContext: BrainRegionGenomeContext> BrainRegionContainerUniversalMut for BrainRegionContainerRefMut<'a, CachingContext> {
    fn get_metadata_mut(&mut self) -> &mut GenomeObjectMetadata {
        match self {
            BrainRegionContainerRefMut::Root(region) => region.get_metadata_mut(),
            BrainRegionContainerRefMut::Inner(region) => region.get_metadata_mut(),
        }
    }
}
//endregion

//endregion


