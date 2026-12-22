//! Making, moving and deleting brain regions. Regions only say where things are shown, so the connectome is only involved when cortical
//! areas are deleted with their region

use super::{DeleteCorticalAreasError, GenomeDesigner};
use crate::basis::brain_region::BrainRegionID;
use crate::basis::brain_region_ports::{PortSignalSource, RegionPorts};
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::cortical_area::CorticalAllowedRegions;
use crate::basis::modulator::ModulatorID;
use crate::data::containers::brain_region::BrainRegionContainer;
use crate::data::containers::{GenomeObjectCoordinate2D, GenomeObjectCoordinate3D, GenomeObjectMetadata, GenomeObjectPositioning};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::collections::HashMap;

/// Why a brain region could not be made, changed or deleted. Each is found before anything is changed
#[derive(Debug, thiserror::Error)]
pub(crate) enum EditBrainRegionError {
    #[error("Brain region {0} does not exist")]
    RegionNotFound(BrainRegionID),
    #[error("There is a brain region of ID {0} already")]
    RegionIdTaken(BrainRegionID),
    #[error("The root region can't be moved or deleted")]
    RootRegion,
    #[error("Cortical area of ID {0} does not exist")]
    CorticalAreaNotFound(CorticalIdentifier),
    #[error("Cortical area {0} can't be in that region. Allowed is {1:?}")]
    AreaNotAllowed(CorticalIdentifier, CorticalAllowedRegions),
    #[error("Brain region {0} would be inside itself")]
    RegionInsideItself(BrainRegionID),
}

/// Something that is in a brain region
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum RegionMember {
    Region(BrainRegionID),
    Area(CorticalIdentifier),
}

/// Where a member of a brain region goes. What is None stays as it is
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct MemberRelocation {
    pub parent: Option<BrainRegionID>,
    pub position_2d: Option<GenomeObjectCoordinate2D>,
    pub position_3d: Option<GenomeObjectCoordinate3D>,
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Makes a brain region under `parent`, and moves `members` into it
    pub(crate) fn create_brain_region(
        &mut self,
        id: BrainRegionID,
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        parent: BrainRegionID,
        members: &[RegionMember],
    ) -> Result<(), EditBrainRegionError> {
        let result = self.create_brain_region_edit(id, metadata, positioning, parent, members);
        self.refresh_ports();
        result
    }

    fn create_brain_region_edit(
        &mut self,
        id: BrainRegionID,
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        parent: BrainRegionID,
        members: &[RegionMember],
    ) -> Result<(), EditBrainRegionError> {
        use EditBrainRegionError as Error;
        if self.contains_brain_region_id(&id) {
            return Err(Error::RegionIdTaken(id));
        }
        if !self.contains_brain_region_id(&parent) {
            return Err(Error::RegionNotFound(parent));
        }
        for member in members {
            match member {
                RegionMember::Area(area) => self.check_area_allowed(area, false)?,
                RegionMember::Region(region) => {
                    self.check_is_inner_region(region)?;
                    // The new region would be in the member it holds
                    if self.is_in_region(&parent, region) {
                        return Err(Error::RegionInsideItself(*region));
                    }
                }
            }
        }
        self.insert_inner_brain_region(id, BrainRegionContainer::new_inner(id.into(), metadata, positioning, parent));
        for member in members {
            self.set_parent(member, id);
        }
        Ok(())
    }

    /// Moves regions and cortical areas to other regions, to other positions, or both. All are checked first, as they are once all moved
    pub(crate) fn relocate_members(&mut self, relocations: &HashMap<RegionMember, MemberRelocation>) -> Result<(), EditBrainRegionError> {
        let result = self.relocate_members_edit(relocations);
        self.refresh_ports();
        result
    }

    fn relocate_members_edit(&mut self, relocations: &HashMap<RegionMember, MemberRelocation>) -> Result<(), EditBrainRegionError> {
        use EditBrainRegionError as Error;
        for (member, relocation) in relocations {
            let to_root = match relocation.parent {
                None => None,
                Some(parent) => Some(self.is_root_region_id(&parent).ok_or(Error::RegionNotFound(parent))?),
            };
            match (member, to_root) {
                (RegionMember::Region(region), _) => self.check_is_inner_region(region)?,
                (RegionMember::Area(area), Some(to_root)) => self.check_area_allowed(area, to_root)?,
                (RegionMember::Area(area), None) if !self.cortical_areas.contains_key(area) => return Err(Error::CorticalAreaNotFound(*area)),
                (RegionMember::Area(_), None) => {}
            }
        }
        // Two regions could each go into the other, so this looks at the tree as it will be. There is no way up that is longer than the
        // number of regions, unless it goes around
        for member in relocations.keys() {
            let RegionMember::Region(region) = member else { continue };
            let mut above = *region;
            for _ in 0..self.total_brain_region_count() {
                let moved_to = relocations.get(&RegionMember::Region(above)).and_then(|relocation| relocation.parent);
                let Some(next) = moved_to.or_else(|| self.parent_of_region(&above)) else {
                    break;
                };
                if next == *region {
                    return Err(Error::RegionInsideItself(*region));
                }
                above = next;
            }
        }

        for (member, relocation) in relocations {
            if let Some(parent) = relocation.parent {
                self.set_parent(member, parent);
            }
            let positioning = match member {
                RegionMember::Region(region) => self.inner_brain_regions.get_mut(region).map(|(region, _)| region.get_positioning_mut()),
                RegionMember::Area(area) => self.cortical_areas.get_mut(area).map(|(area, _)| &mut area.positioning),
            };
            let Some(positioning) = positioning else { continue };
            if let Some(position) = relocation.position_2d {
                positioning.position_2d = position;
            }
            if let Some(position) = relocation.position_3d {
                positioning.position_3d = position;
            }
        }
        Ok(())
    }

    /// Deletes a brain region. What was in it goes to the region it was in
    pub(crate) fn delete_brain_region(&mut self, id: &BrainRegionID) -> Result<(), EditBrainRegionError> {
        let result = self.delete_brain_region_edit(id);
        self.refresh_ports();
        result
    }

    fn delete_brain_region_edit(&mut self, id: &BrainRegionID) -> Result<(), EditBrainRegionError> {
        self.check_is_inner_region(id)?;
        let (region, context) = &self.inner_brain_regions[id];
        let parent = region.hierarchy.parent_region;
        let members: Vec<RegionMember> = context
            .contained_cortical_areas
            .iter()
            .copied()
            .map(RegionMember::Area)
            .chain(context.contained_brain_regions.iter().copied().map(RegionMember::Region))
            .collect();
        let to_root = parent == *self.get_root_brain_region_id();
        for member in &members {
            if let RegionMember::Area(area) = member {
                self.check_area_allowed(area, to_root)?;
            }
        }
        for member in &members {
            self.set_parent(member, parent);
        }
        self.forget_brain_region(id);
        Ok(())
    }

    /// Deletes a brain region with all regions and cortical areas in it, however deep. If the areas can't be deleted, the regions stay. A
    /// modulator goes with the area in it that it made to be its driver. The result names those that watched another area in it, as
    /// `delete_cortical_areas` does
    pub(crate) async fn delete_brain_region_and_members(
        &mut self,
        id: &BrainRegionID,
    ) -> Result<Vec<ModulatorID>, DeleteBrainRegionAndMembersError<FIQ>> {
        let result = self.delete_brain_region_and_members_edit(id).await;
        self.refresh_ports();
        result
    }

    async fn delete_brain_region_and_members_edit(
        &mut self,
        id: &BrainRegionID,
    ) -> Result<Vec<ModulatorID>, DeleteBrainRegionAndMembersError<FIQ>> {
        self.check_is_inner_region(id)?;
        let mut regions = vec![*id];
        let mut areas: Vec<CorticalIdentifier> = Vec::new();
        let mut looked_at = 0;
        while let Some(region) = regions.get(looked_at) {
            let context = &self.inner_brain_regions[region].1;
            areas.extend(context.contained_cortical_areas.iter().copied());
            regions.extend(context.contained_brain_regions.iter().copied());
            looked_at += 1;
        }
        let without_driver = match areas.is_empty() {
            true => Vec::new(),
            false => self.delete_areas_and_modulators(&areas).await?,
        };
        // The deepest first, so that none is left without the region it is in
        for region in regions.iter().rev() {
            self.forget_brain_region(region);
        }
        Ok(without_driver)
    }

    /// That the region exists and isn't the root
    fn check_is_inner_region(&self, id: &BrainRegionID) -> Result<(), EditBrainRegionError> {
        match self.is_root_region_id(id) {
            Some(false) => Ok(()),
            Some(true) => Err(EditBrainRegionError::RootRegion),
            None => Err(EditBrainRegionError::RegionNotFound(*id)),
        }
    }

    /// That the area exists, and may be in the root region or in another
    fn check_area_allowed(&self, id: &CorticalIdentifier, in_root: bool) -> Result<(), EditBrainRegionError> {
        let (area, _) = self.cortical_areas.get(id).ok_or(EditBrainRegionError::CorticalAreaNotFound(*id))?;
        let allowed = area.neurogenesis.get_allowed_regions();
        let is_allowed = if in_root {
            allowed.is_root_allowed()
        } else {
            allowed.is_inner_allowed()
        };
        if is_allowed {
            Ok(())
        } else {
            Err(EditBrainRegionError::AreaNotAllowed(*id, allowed))
        }
    }

    /// The region a region is in. None for the root
    fn parent_of_region(&self, id: &BrainRegionID) -> Option<BrainRegionID> {
        self.inner_brain_regions.get(id).map(|(region, _)| region.hierarchy.parent_region)
    }

    /// Whether a region is the other, or in it, however deep
    fn is_in_region(&self, id: &BrainRegionID, other: &BrainRegionID) -> bool {
        let mut above = Some(*id);
        while let Some(region) = above {
            if region == *other {
                return true;
            }
            above = self.parent_of_region(&region);
        }
        false
    }

    /// Moves something from the region it is in to another, both of which exist
    fn set_parent(&mut self, member: &RegionMember, to: BrainRegionID) {
        let from = match member {
            RegionMember::Region(id) => self
                .inner_brain_regions
                .get_mut(id)
                .map(|(region, _)| core::mem::replace(&mut region.hierarchy.parent_region, to)),
            RegionMember::Area(id) => self
                .cortical_areas
                .get_mut(id)
                .map(|(area, _)| core::mem::replace(&mut area.parent_region, to)),
        };
        let Some(from) = from else { return };
        // A signal type a person stated moves with its area. The next refresh drops the rest of what the old region said
        if let RegionMember::Area(id) = member {
            if from != to {
                let stated = self
                    .region_ports_mut(&from)
                    .filter(|ports| ports.signal(id).is_some_and(|signal| signal.source == PortSignalSource::Author))
                    .and_then(|ports| ports.take_signal(id));
                if let (Some(signal), Some(ports)) = (stated, self.region_ports_mut(&to)) {
                    ports.set_signal(*id, signal);
                }
            }
        }
        if let Some(context) = self.region_context_mut(&from) {
            match member {
                RegionMember::Region(id) => context.contained_brain_regions.remove(id),
                RegionMember::Area(id) => context.contained_cortical_areas.remove(id),
            };
        }
        if let Some(context) = self.region_context_mut(&to) {
            match member {
                RegionMember::Region(id) => context.contained_brain_regions.insert(*id),
                RegionMember::Area(id) => context.contained_cortical_areas.insert(*id),
            };
        }
    }

    fn region_context_mut(&mut self, id: &BrainRegionID) -> Option<&mut super::BrainRegionDesignerContext> {
        if self.get_root_brain_region_id() == id {
            return Some(&mut self.root_brain_region.1);
        }
        self.inner_brain_regions.get_mut(id).map(|(_, context)| context)
    }

    fn region_ports_mut(&mut self, id: &BrainRegionID) -> Option<&mut RegionPorts> {
        if self.get_root_brain_region_id() == id {
            return Some(&mut self.root_brain_region.0.ports);
        }
        self.inner_brain_regions.get_mut(id).map(|(region, _)| &mut region.ports)
    }

    /// Removes an empty region
    fn forget_brain_region(&mut self, id: &BrainRegionID) {
        let Some((region, _)) = self.inner_brain_regions.remove(id) else {
            return;
        };
        if let Some(context) = self.region_context_mut(&region.hierarchy.parent_region) {
            context.contained_brain_regions.remove(id);
        }
    }
}

/// Why a brain region could not be deleted with its members
#[derive(Debug, thiserror::Error)]
pub(crate) enum DeleteBrainRegionAndMembersError<FIQ: FeagiIndexQuantization> {
    #[error(transparent)]
    Region(#[from] EditBrainRegionError),
    #[error(transparent)]
    Areas(#[from] DeleteCorticalAreasError<FIQ>),
}
