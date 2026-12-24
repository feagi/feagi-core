//! Keeping the ports of the regions right after the brain changed, for the designer and the builder alike

use crate::basis::brain_region::BrainRegionID;
use crate::basis::brain_region_ports::{PortSignal, PortSignalSource, RegionPorts};
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::basis::cortical_area::motor::unit_area::CSTMotorUnitArea;
use crate::basis::cortical_area::sensor::unit_area::CSTSensorUnitArea;
use crate::basis::cortical_area::CorticalSubType;
use feagi_io_units::AreaCoding;
use std::collections::{HashMap, HashSet};

/// A region with its ports, which are changed where they are
pub(crate) struct RegionToRefresh<'a> {
    pub id: BrainRegionID,
    /// None for the root
    pub parent: Option<BrainRegionID>,
    pub ports: &'a mut RegionPorts,
}

/// What a refresh asks about an area
#[derive(Clone, Copy)]
pub(crate) struct AreaToRefresh {
    pub region: BrainRegionID,
    /// Known for areas of sensor and motor units
    pub coding: Option<AreaCoding>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Input,
    Output,
}

/// The side of a region a sensor or motor area feeds: a sensor comes in, and a motor goes out
fn side_of(area: &CorticalIdentifier) -> Option<Side> {
    if CSTSensorUnitArea::owns_cortical_identifier(area) {
        Some(Side::Input)
    } else if CSTMotorUnitArea::owns_cortical_identifier(area) {
        Some(Side::Output)
    } else {
        None
    }
}

/// Drops the listed areas that are no ports any more, the deepest regions first, and the signal types of members that are on no list. Then works out the signal types of the
/// ports that are members, unless a person stated them. `wires` are the connections from one area to another that carry
/// a signal: mappings with at least one rule, memory inputs and learned mappings
pub(crate) fn refresh_ports(
    mut regions: Vec<RegionToRefresh<'_>>,
    areas: &HashMap<CorticalIdentifier, AreaToRefresh>,
    wires: &[(CorticalIdentifier, CorticalIdentifier)],
) {
    let parents: HashMap<BrainRegionID, Option<BrainRegionID>> = regions.iter().map(|region| (region.id, region.parent)).collect();
    let depth = |id: BrainRegionID| {
        let mut depth = 0;
        let mut above = parents.get(&id).copied().flatten();
        while let Some(region) = above.filter(|_| depth < parents.len()) {
            depth += 1;
            above = parents.get(&region).copied().flatten();
        }
        depth
    };
    regions.sort_by_cached_key(|region| core::cmp::Reverse(depth(region.id)));

    // The ports the child regions of each region have, per side
    let mut from_inputs: HashMap<BrainRegionID, HashSet<CorticalIdentifier>> = HashMap::new();
    let mut from_outputs: HashMap<BrainRegionID, HashSet<CorticalIdentifier>> = HashMap::new();
    for region in &mut regions {
        let id = region.id;
        let is_member = |area: &CorticalIdentifier| areas.get(area).is_some_and(|area| area.region == id);
        for (from_children, side) in [(&mut from_inputs, Side::Input), (&mut from_outputs, Side::Output)] {
            let exported = from_children.remove(&id).unwrap_or_default();
            let keep = |area: &CorticalIdentifier| is_member(area) || exported.contains(area);
            let kept = match side {
                Side::Input => {
                    region.ports.retain_inputs(keep);
                    region.ports.inputs()
                }
                Side::Output => {
                    region.ports.retain_outputs(keep);
                    region.ports.outputs()
                }
            };
            if let Some(parent) = region.parent {
                from_children.entry(parent).or_default().extend(kept.iter().copied());
            }
        }
    }

    let mut into: HashMap<CorticalIdentifier, Vec<CorticalIdentifier>> = HashMap::new();
    let mut out_of: HashMap<CorticalIdentifier, Vec<CorticalIdentifier>> = HashMap::new();
    for (source, destination) in wires {
        into.entry(*destination).or_default().push(*source);
        out_of.entry(*source).or_default().push(*destination);
    }

    for region in &mut regions {
        let id = region.id;
        let is_member = |area: &CorticalIdentifier| areas.get(area).is_some_and(|area| area.region == id);
        let ports: Vec<(CorticalIdentifier, Side)> = region
            .ports
            .inputs()
            .iter()
            .map(|area| (*area, Side::Input))
            .chain(region.ports.outputs().iter().map(|area| (*area, Side::Output)))
            .filter(|(area, _)| is_member(area))
            .collect();
        let member_ports: HashSet<CorticalIdentifier> = ports.iter().map(|(area, _)| *area).collect();
        // An area that is on no list has no signal type, also not a stated one
        region.ports.retain_signals(|area, _| member_ports.contains(area));
        for (area, side) in ports {
            if region.ports.signal(&area).is_some_and(|signal| signal.source == PortSignalSource::Author) {
                continue;
            }
            let peers = match side {
                Side::Input => into.get(&area),
                Side::Output => out_of.get(&area),
            };
            // With nothing to work it out from, what is stored stays
            if let Some(signal) = derived_signal(area, side, id, areas, peers.map_or(&[], Vec::as_slice)) {
                region.ports.set_signal(area, signal);
            }
        }
    }
}

/// What a port carries: its own coding if it is a sensor or motor area, else what the sensor areas wired into an input
/// port, or the motor areas an output port is wired to, agree on. Areas of the port's own region don't count. None
/// if there is no such area, or the coding of one isn't known
fn derived_signal(
    port: CorticalIdentifier,
    side: Side,
    region: BrainRegionID,
    areas: &HashMap<CorticalIdentifier, AreaToRefresh>,
    peers: &[CorticalIdentifier],
) -> Option<PortSignal> {
    if side_of(&port).is_some() {
        return areas.get(&port)?.coding.map(PortSignal::of_coding);
    }
    let mut merged: Option<PortSignal> = None;
    for peer in peers.iter().filter(|peer| side_of(peer) == Some(side)) {
        let area = areas.get(peer)?;
        if area.region == region {
            continue;
        }
        let signal = PortSignal::of_coding(area.coding?);
        merged = Some(merged.map_or(signal, |merged| merged.agreed_with(signal)));
    }
    merged
}
