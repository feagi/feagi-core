//! Making, moving and deleting brain regions. Regions only say where things are shown, so the connectome is only involved when cortical
//! areas are deleted with their region

use super::board::{Board, BoardRegion};
use super::{BoardRuleError, DeleteCorticalAreasError, GenomeDesigner, NamedViolation, RegionPortsEdit};
use crate::feagi_genome::basis::brain_region::BrainRegionID;
use crate::feagi_genome::basis::brain_region_ports::{PortSignal, PortSignalSource, RegionPorts};
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::basis::cortical_area::CorticalAllowedRegions;
use crate::feagi_genome::basis::modulator::ModulatorID;
use crate::feagi_genome::data::containers::brain_region::BrainRegionContainer;
use crate::feagi_genome::data::containers::{GenomeObjectCoordinate2D, GenomeObjectCoordinate3D, GenomeObjectMetadata, GenomeObjectPositioning};
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::collections::HashMap;

/// Why a brain region could not be made, changed or deleted. Each is found before anything is changed
#[derive(Debug, thiserror::Error)]
pub(in crate::feagi_genome) enum EditBrainRegionError {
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
    #[error(transparent)]
    BoardRule(#[from] BoardRuleError),
}

/// What moving members did to ports
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::feagi_genome) struct MoveReport {
    /// Ports that were dropped or marked, in plain words
    pub notices: Vec<String>,
    /// The violations of the board rule there still are. All of them were there before the move
    pub violations: Vec<NamedViolation>,
}

/// Something that is in a brain region
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::feagi_genome) enum RegionMember {
    Region(BrainRegionID),
    Area(CorticalIdentifier),
}

/// Where a member of a brain region goes. What is None stays as it is
#[derive(Clone, Copy, Debug, Default)]
pub(in crate::feagi_genome) struct MemberRelocation {
    pub parent: Option<BrainRegionID>,
    pub position_2d: Option<GenomeObjectCoordinate2D>,
    pub position_3d: Option<GenomeObjectCoordinate3D>,
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Makes a brain region under `parent`, and moves `members` into it. `ports` are those asked for the new region: a listed area
    /// that is no port of it is dropped, as is a signal type of an area that is not a listed member. All or nothing
    pub(in crate::feagi_genome) fn create_brain_region(
        &mut self,
        id: BrainRegionID,
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        parent: BrainRegionID,
        members: &[RegionMember],
        ports: RegionPortsEdit,
    ) -> Result<MoveReport, EditBrainRegionError> {
        let result = self.create_brain_region_edit(id, metadata, positioning, parent, members, ports);
        self.refresh_ports();
        result.map(|notices| self.move_report(notices))
    }

    fn create_brain_region_edit(
        &mut self,
        id: BrainRegionID,
        metadata: GenomeObjectMetadata,
        positioning: GenomeObjectPositioning,
        parent: BrainRegionID,
        members: &[RegionMember],
        ports: RegionPortsEdit,
    ) -> Result<Vec<String>, EditBrainRegionError> {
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
        let mut board = self.board();
        let asked = RegionPorts::new(ports.inputs.unwrap_or_default(), ports.outputs.unwrap_or_default(), Vec::new());
        let new_region = BoardRegion {
            parent: Some(parent),
            name: metadata.name.clone(),
            inputs: asked.inputs().to_vec(),
            outputs: asked.outputs().to_vec(),
        };
        board.regions.insert(id, new_region);
        let moves: Vec<(RegionMember, BrainRegionID)> = members.iter().map(|member| (*member, id)).collect();
        let notices = board.move_members(&moves)?;
        self.insert_inner_brain_region(id, BrainRegionContainer::new_inner(id.into(), metadata, positioning, parent));
        self.apply_moves(&moves, board);
        self.state_new_region_signals(&id, ports.signals);
        Ok(notices)
    }

    /// Signal types asked for a region that was just made. Only a listed member takes one, so that none is left hidden
    fn state_new_region_signals(&mut self, id: &BrainRegionID, signals: Vec<(CorticalIdentifier, Option<PortSignal>)>) {
        for (area, signal) in signals {
            let is_member = self.cortical_areas.get(&area).is_some_and(|(area, _)| area.parent_region == *id);
            let Some(ports) = self.region_ports_mut(id) else { return };
            match signal {
                Some(signal) if is_member && (ports.inputs().contains(&area) || ports.outputs().contains(&area)) => {
                    ports.set_signal(
                        area,
                        PortSignal {
                            source: PortSignalSource::Author,
                            ..signal
                        },
                    );
                }
                Some(_) => {}
                None => {
                    ports.take_signal(&area);
                }
            }
        }
    }

    /// Moves regions and cortical areas to other regions, to other positions, or both. All are checked first, as they are once all moved
    pub(in crate::feagi_genome) fn relocate_members(&mut self, relocations: &HashMap<RegionMember, MemberRelocation>) -> Result<MoveReport, EditBrainRegionError> {
        let result = self.relocate_members_edit(relocations);
        self.refresh_ports();
        result.map(|notices| self.move_report(notices))
    }

    fn relocate_members_edit(&mut self, relocations: &HashMap<RegionMember, MemberRelocation>) -> Result<Vec<String>, EditBrainRegionError> {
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

        let mut moves: Vec<(RegionMember, BrainRegionID)> = relocations
            .iter()
            .filter_map(|(member, relocation)| Some((*member, relocation.parent?)))
            .collect();
        // So that the same request gives the same notices
        moves.sort_by_key(|(member, _)| member_order(member));
        let mut board = self.board();
        let notices = board.move_members(&moves)?;
        self.apply_moves(&moves, board);

        for (member, relocation) in relocations {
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
        Ok(notices)
    }

    /// Deletes a brain region. What was in it goes to the region it was in
    pub(in crate::feagi_genome) fn delete_brain_region(&mut self, id: &BrainRegionID) -> Result<MoveReport, EditBrainRegionError> {
        let result = self.delete_brain_region_edit(id);
        self.refresh_ports();
        result.map(|notices| self.move_report(notices))
    }

    fn delete_brain_region_edit(&mut self, id: &BrainRegionID) -> Result<Vec<String>, EditBrainRegionError> {
        self.check_is_inner_region(id)?;
        let (region, context) = &self.inner_brain_regions[id];
        let parent = region.hierarchy.parent_region;
        let mut members: Vec<RegionMember> = context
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
        members.sort_by_key(member_order);
        let moves: Vec<(RegionMember, BrainRegionID)> = members.into_iter().map(|member| (member, parent)).collect();
        let mut board = self.board();
        let notices = board.move_members(&moves)?;
        self.apply_moves(&moves, board);
        self.forget_brain_region(id);
        Ok(notices)
    }

    fn move_report(&self, notices: Vec<String>) -> MoveReport {
        MoveReport {
            notices,
            violations: self.crossing_violations(),
        }
    }

    /// Moves members as was tried on the board, and gives the regions the lists of ports that came of it
    fn apply_moves(&mut self, moves: &[(RegionMember, BrainRegionID)], board: Board) {
        for (member, to) in moves {
            self.set_parent(member, *to);
        }
        for (id, region) in board.regions {
            if let Some(ports) = self.region_ports_mut(&id) {
                ports.set_lists(region.inputs, region.outputs);
            }
        }
    }

    /// Deletes a region with all regions and areas in it; if areas can't be deleted the regions stay.
    /// A modulator goes with the driver area it made; the result names those that watched other areas.
    pub(in crate::feagi_genome) async fn delete_brain_region_and_members(
        &mut self,
        id: &BrainRegionID,
    ) -> Result<Vec<ModulatorID>, DeleteBrainRegionAndMembersError<FIQ>> {
        let result = self.delete_brain_region_and_members_edit(id).await;
        self.refresh_ports();
        result
    }

    async fn delete_brain_region_and_members_edit(&mut self, id: &BrainRegionID) -> Result<Vec<ModulatorID>, DeleteBrainRegionAndMembersError<FIQ>> {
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

    pub(super) fn region_ports_mut(&mut self, id: &BrainRegionID) -> Option<&mut RegionPorts> {
        if self.get_root_brain_region_id() == id {
            return Some(&mut self.root_brain_region.0.ports);
        }
        self.inner_brain_regions.get_mut(id).map(|(region, _)| &mut region.ports)
    }

    /// Removes an empty region
    pub(super) fn forget_brain_region(&mut self, id: &BrainRegionID) {
        let Some((region, _)) = self.inner_brain_regions.remove(id) else {
            return;
        };
        if let Some(context) = self.region_context_mut(&region.hierarchy.parent_region) {
            context.contained_brain_regions.remove(id);
        }
    }
}

/// Areas before regions, each in the order of their IDs
fn member_order(member: &RegionMember) -> (bool, String) {
    match member {
        RegionMember::Area(id) => (false, id.to_base_64().to_string()),
        RegionMember::Region(id) => (true, id.to_uuid_string()),
    }
}

/// Why a brain region could not be deleted with its members
#[derive(Debug, thiserror::Error)]
pub(in crate::feagi_genome) enum DeleteBrainRegionAndMembersError<FIQ: FeagiIndexQuantization> {
    #[error(transparent)]
    Region(#[from] EditBrainRegionError),
    #[error(transparent)]
    Areas(#[from] DeleteCorticalAreasError<FIQ>),
}
