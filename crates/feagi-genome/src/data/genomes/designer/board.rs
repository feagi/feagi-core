//! The board rule: a connection crosses the edge of a brain region only from an output port to an input port, at every edge between its
//! two areas and the lowest region that holds both. Edits are refused only for what they would add, so this works on a copy of what it
//! needs, on which an edit is tried before the genome or the connectome is changed

use super::{GenomeDesigner, RegionMember};
use crate::basis::brain_region::BrainRegionID;
use crate::basis::brain_region_ports::RegionPorts;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::error_words::{error_words, ErrorWords};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::collections::{HashMap, HashSet};

/// How many violations a refusal names
const VIOLATIONS_NAMED: usize = 8;

/// Which edge of a region a port is on
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PortSide {
    /// A connection that enters the region needs its destination as an input port
    Input,
    /// A connection that leaves the region needs its source as an output port
    Output,
}

impl PortSide {
    pub(crate) const fn word(self) -> &'static str {
        match self {
            Self::Input => "input",
            Self::Output => "output",
        }
    }
}

/// One connection that crosses the edge of a region without going through a port of it
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct CrossingViolation {
    pub source: CorticalIdentifier,
    pub destination: CorticalIdentifier,
    /// The region whose edge is crossed
    pub region: BrainRegionID,
    pub side: PortSide,
}

/// A violation, with what it says in plain words
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NamedViolation {
    pub violation: CrossingViolation,
    pub message: String,
}

/// An edit is refused as it would add these violations. Nothing was changed
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub(crate) struct BoardRuleError(pub ErrorWords);

impl BoardRuleError {
    pub(super) fn new(violations: &[NamedViolation]) -> Self {
        const REFUSAL: &str = "Rejected: it would add mappings that cross a brain region edge without going through its ports: ";
        let room = ErrorWords::new().capacity() - REFUSAL.len();
        Self(error_words(format_args!("{REFUSAL}{}", listed(violations, room))))
    }
}

/// Up to [`VIOLATIONS_NAMED`] whole entries, as many as fit in `room` bytes with the count of the others after them
fn listed(violations: &[NamedViolation], room: usize) -> String {
    let mut named = violations.len().min(VIOLATIONS_NAMED);
    loop {
        let mut lines: Vec<String> = violations.iter().take(named).map(|violation| violation.message.clone()).collect();
        if violations.len() > named {
            lines.push(format!("... and {} more", violations.len() - named));
        }
        let text = lines.join("; ");
        if text.len() <= room || named == 0 {
            return text;
        }
        named -= 1;
    }
}

#[derive(Clone, Debug)]
pub(super) struct BoardRegion {
    /// None for the root
    pub parent: Option<BrainRegionID>,
    pub name: String,
    pub inputs: Vec<CorticalIdentifier>,
    pub outputs: Vec<CorticalIdentifier>,
}

impl BoardRegion {
    pub(super) fn list_mut(&mut self, side: PortSide) -> &mut Vec<CorticalIdentifier> {
        match side {
            PortSide::Input => &mut self.inputs,
            PortSide::Output => &mut self.outputs,
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct BoardArea {
    pub region: BrainRegionID,
    pub name: String,
}

/// The ports of one region, as its own lists and those of its children make them: inputs and outputs
pub(super) type EffectivePorts = (HashSet<CorticalIdentifier>, HashSet<CorticalIdentifier>);

/// The regions, the areas and the connections the rule is about
#[derive(Clone, Debug)]
pub(super) struct Board {
    pub regions: HashMap<BrainRegionID, BoardRegion>,
    pub areas: HashMap<CorticalIdentifier, BoardArea>,
    /// The judged connections
    pub wires: Vec<(CorticalIdentifier, CorticalIdentifier)>,
}

impl Board {
    /// The region, the one it is in, and so on up to the root
    pub(super) fn chain_up(&self, region: BrainRegionID) -> Vec<BrainRegionID> {
        let mut chain = vec![region];
        let mut current = region;
        while let Some(parent) = self.regions.get(&current).and_then(|region| region.parent) {
            if chain.len() > self.regions.len() {
                break;
            }
            chain.push(parent);
            current = parent;
        }
        chain
    }

    /// A region's port is an area on its list that is a member of it, or a port of a direct child on the same side
    pub(super) fn effective_ports(&self) -> HashMap<BrainRegionID, EffectivePorts> {
        let mut deepest_first: Vec<(usize, BrainRegionID)> = self.regions.keys().map(|id| (self.chain_up(*id).len(), *id)).collect();
        deepest_first.sort_by_key(|(depth, _)| core::cmp::Reverse(*depth));
        let mut of_children: HashMap<BrainRegionID, EffectivePorts> = HashMap::new();
        let mut ports = HashMap::with_capacity(self.regions.len());
        for (_, id) in deepest_first {
            let region = &self.regions[&id];
            let exported = of_children.remove(&id).unwrap_or_default();
            let keep = |list: &[CorticalIdentifier], exported: &HashSet<CorticalIdentifier>| -> HashSet<CorticalIdentifier> {
                list.iter()
                    .filter(|area| self.areas.get(area).is_some_and(|area| area.region == id) || exported.contains(area))
                    .copied()
                    .collect()
            };
            let kept = (keep(&region.inputs, &exported.0), keep(&region.outputs, &exported.1));
            if let Some(parent) = region.parent {
                let above = of_children.entry(parent).or_default();
                above.0.extend(kept.0.iter().copied());
                above.1.extend(kept.1.iter().copied());
            }
            ports.insert(id, kept);
        }
        ports
    }

    /// Every violation among the connections, in the order of their areas, each from the area's own region upward
    pub(super) fn violations(&self) -> Vec<CrossingViolation> {
        let ports = self.effective_ports();
        let mut wires = self.wires.clone();
        wires.sort_by_key(|(source, destination)| (source.to_bytes(), destination.to_bytes()));
        wires.dedup();
        let mut found = Vec::new();
        for (source, destination) in wires {
            let (Some(from), Some(to)) = (self.areas.get(&source), self.areas.get(&destination)) else {
                continue;
            };
            if from.region == to.region {
                continue;
            }
            let (from_chain, to_chain) = (self.chain_up(from.region), self.chain_up(to.region));
            for region in from_chain.iter().take_while(|region| !to_chain.contains(region)) {
                if !ports.get(region).is_some_and(|ports| ports.1.contains(&source)) {
                    found.push(CrossingViolation {
                        source,
                        destination,
                        region: *region,
                        side: PortSide::Output,
                    });
                }
            }
            for region in to_chain.iter().take_while(|region| !from_chain.contains(region)) {
                if !ports.get(region).is_some_and(|ports| ports.0.contains(&destination)) {
                    found.push(CrossingViolation {
                        source,
                        destination,
                        region: *region,
                        side: PortSide::Input,
                    });
                }
            }
        }
        found
    }

    /// The violations there are now that were not there before
    pub(super) fn added_since(&self, before: &[CrossingViolation]) -> Vec<CrossingViolation> {
        let known: HashSet<&CrossingViolation> = before.iter().collect();
        self.violations().into_iter().filter(|violation| !known.contains(violation)).collect()
    }

    pub(super) fn area_label(&self, id: &CorticalIdentifier) -> String {
        self.areas
            .get(id)
            .map(|area| area.name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| id.to_base_64().to_string())
    }

    pub(super) fn region_label(&self, id: &BrainRegionID) -> String {
        self.regions
            .get(id)
            .map(|region| region.name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| id.to_uuid_string())
    }

    pub(super) fn named(&self, violations: Vec<CrossingViolation>) -> Vec<NamedViolation> {
        violations
            .into_iter()
            .map(|violation| {
                let end = match violation.side {
                    PortSide::Output => "source is not an output port",
                    PortSide::Input => "destination is not an input port",
                };
                let message = format!(
                    "{} -> {}: {} of brain region {}",
                    self.area_label(&violation.source),
                    self.area_label(&violation.destination),
                    end,
                    self.region_label(&violation.region)
                );
                NamedViolation { violation, message }
            })
            .collect()
    }

    /// Refuses what was changed on this board since `before`, if that added violations
    pub(super) fn check_added_since(&self, before: &[CrossingViolation]) -> Result<(), BoardRuleError> {
        let added = self.added_since(before);
        match added.is_empty() {
            true => Ok(()),
            false => Err(BoardRuleError::new(&self.named(added))),
        }
    }

    /// Refuses new connections if any of them crosses an edge outside its ports
    pub(super) fn check_new_wires(&mut self, wires: &[(CorticalIdentifier, CorticalIdentifier)]) -> Result<(), BoardRuleError> {
        let before = self.violations();
        self.wires.extend_from_slice(wires);
        self.check_added_since(&before)
    }

    /// Moves members to other regions, all of which are on the board, and marks the moved areas as ports where their connections cross
    /// an edge. An area that is moved leaves the lists of the region it was in. Gives what this did to ports, in plain words. Refused if
    /// violations would be added that marking the moved areas can't avoid
    pub(super) fn move_members(&mut self, moves: &[(RegionMember, BrainRegionID)]) -> Result<Vec<String>, BoardRuleError> {
        let before = self.violations();
        let mut notices = Vec::new();
        let mut moved: HashSet<CorticalIdentifier> = HashSet::new();
        let mut moved_regions: Vec<BrainRegionID> = Vec::new();
        for (member, to) in moves {
            match member {
                RegionMember::Area(id) => {
                    let name = self.area_label(id);
                    let Some(area) = self.areas.get_mut(id) else { continue };
                    let from = core::mem::replace(&mut area.region, *to);
                    if from == *to {
                        continue;
                    }
                    moved.insert(*id);
                    let region_name = self.region_label(&from);
                    let Some(region) = self.regions.get_mut(&from) else { continue };
                    for side in [PortSide::Input, PortSide::Output] {
                        let list = region.list_mut(side);
                        if list.contains(id) {
                            list.retain(|other| other != id);
                            notices.push(format!(
                                "{name} was an {} port of {region_name} and was removed from its ports",
                                side.word()
                            ));
                        }
                    }
                }
                RegionMember::Region(id) => {
                    let Some(region) = self.regions.get_mut(id) else { continue };
                    if region.parent != Some(*to) {
                        region.parent = Some(*to);
                        moved_regions.push(*id);
                    }
                }
            }
        }
        for (id, area) in &self.areas {
            if self.chain_up(area.region).iter().any(|region| moved_regions.contains(region)) {
                moved.insert(*id);
            }
        }

        for violation in self.added_since(&before) {
            let area = match violation.side {
                PortSide::Output => violation.source,
                PortSide::Input => violation.destination,
            };
            if !moved.contains(&area) {
                continue;
            }
            let Some(own) = self.areas.get(&area).map(|area| area.region) else {
                continue;
            };
            // From the area's own region upward, so a region lists a port before the one above exports it
            for id in self.chain_up(own) {
                let (name, region_name) = (self.area_label(&area), self.region_label(&id));
                if let Some(region) = self.regions.get_mut(&id) {
                    let list = region.list_mut(violation.side);
                    if !list.contains(&area) {
                        list.push(area);
                        notices.push(format!(
                            "{name} was designated as an {} port of {region_name} because its mappings cross that region's edge",
                            violation.side.word()
                        ));
                    }
                }
                if id == violation.region {
                    break;
                }
            }
        }
        self.check_added_since(&before)?;
        Ok(notices)
    }
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// The connections the board rule is about, and which say what a port carries: mappings with at least one rule, memory inputs and
    /// learned mappings, and from a memory area to its twins. Making a twin is not judged, as only new wires given to
    /// [`Board::check_new_wires`] are, but the connection it has is, as any other
    pub(super) fn judged_connections(&self) -> Vec<(CorticalIdentifier, CorticalIdentifier)> {
        self.mappings_voxel_to_voxel
            .iter()
            .filter(|(_, (mapping, _))| !mapping.get_mappings().is_empty())
            .map(|(id, _)| (id.source, id.destination))
            .chain(self.memory_inputs.keys().map(|id| (id.source, id.memory)))
            .chain(
                self.memory_inputs
                    .iter()
                    .filter_map(|(id, input)| input.twin.map(|twin| (id.memory, twin))),
            )
            .chain(self.learned_mappings.keys().map(|id| (id.source, id.destination)))
            .collect()
    }

    /// Every connection: also mappings without rules
    pub(super) fn all_connections(&self) -> Vec<(CorticalIdentifier, CorticalIdentifier)> {
        let without_rules = self
            .mappings_voxel_to_voxel
            .iter()
            .filter(|(_, (mapping, _))| mapping.get_mappings().is_empty())
            .map(|(id, _)| (id.source, id.destination));
        self.judged_connections().into_iter().chain(without_rules).collect()
    }

    /// A copy of the genome as the board rule sees it
    pub(super) fn board(&self) -> Board {
        let board_region = |parent, name: &str, ports: &RegionPorts| BoardRegion {
            parent,
            name: name.to_string(),
            inputs: ports.inputs().to_vec(),
            outputs: ports.outputs().to_vec(),
        };
        let root = &self.root_brain_region.0;
        let regions = core::iter::once((root.hierarchy.root_id, board_region(None, &root.metadata.name, &root.ports)))
            .chain(self.inner_brain_regions.iter().map(|(id, (region, _))| {
                (
                    *id,
                    board_region(Some(region.hierarchy.parent_region), &region.metadata.name, &region.ports),
                )
            }))
            .collect();
        let areas = self
            .cortical_areas
            .iter()
            .map(|(id, (area, _))| {
                (
                    *id,
                    BoardArea {
                        region: area.parent_region,
                        name: area.metadata.name.clone(),
                    },
                )
            })
            .collect();
        Board {
            regions,
            areas,
            wires: self.judged_connections(),
        }
    }

    /// Every violation the genome has now. Loaded genomes may have some, which stay editable
    pub(crate) fn crossing_violations(&self) -> Vec<NamedViolation> {
        let board = self.board();
        board.named(board.violations())
    }
}
