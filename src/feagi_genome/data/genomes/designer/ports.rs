//! Keeping the ports of the regions right. Every edit that changes mappings, memory inputs, learned mappings, membership or
//! areas ends with [`GenomeDesigner::refresh_ports`], also one that failed part way

use super::{BoardRuleError, GenomeDesigner};
use crate::feagi_genome::basis::brain_region::BrainRegionID;
use crate::feagi_genome::basis::brain_region_ports::{PortSignal, PortSignalSource, RegionPorts};
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::basis::error_words::{error_words, ErrorWords};
use crate::feagi_genome::data::genomes::port_refresh::{self, AreaToRefresh, RegionToRefresh};
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::collections::{HashMap, HashSet};

/// What to change of the ports of one region. What is None stays as it is
#[derive(Clone, Debug, Default)]
pub(in crate::feagi_genome) struct RegionPortsEdit {
    pub inputs: Option<Vec<CorticalIdentifier>>,
    pub outputs: Option<Vec<CorticalIdentifier>>,
    /// Some states the signal type of a port, whatever source it names. None takes a stated one back, so the wiring decides again
    pub signals: Vec<(CorticalIdentifier, Option<PortSignal>)>,
}

/// Why the ports of a region could not be changed. Nothing was changed then
#[derive(Debug, thiserror::Error)]
pub(in crate::feagi_genome) enum EditRegionPortsError {
    #[error("Brain region {0} does not exist")]
    RegionNotFound(BrainRegionID),
    /// Names the area, the region and the side
    #[error("{0}")]
    NotAPort(ErrorWords),
    /// Names the area and the region
    #[error("{0}")]
    ExportedPort(ErrorWords),
    /// Names the area and the region
    #[error("{0}")]
    NotDesignated(ErrorWords),
    #[error(transparent)]
    BoardRule(#[from] BoardRuleError),
}

/// The ports of one region, as they are read
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::feagi_genome) struct RegionPortView {
    /// The members that a connection from another region reaches, in the order of their IDs
    pub inputs: Vec<CorticalIdentifier>,
    /// The members that connect to an area of another region, in the order of their IDs
    pub outputs: Vec<CorticalIdentifier>,
    /// The ports, in the order they were declared in
    pub designated_inputs: Vec<CorticalIdentifier>,
    pub designated_outputs: Vec<CorticalIdentifier>,
    /// Of the ports, in the order of their IDs. That of an exported port is read from the region that owns it
    pub signals: Vec<(CorticalIdentifier, PortSignal)>,
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Drops the listed areas that are no ports of their region any more, and works out the signal types of the others from
    /// the wiring. What a person stated stays. Doesn't ask the connectome
    pub(in crate::feagi_genome) fn refresh_ports(&mut self) {
        let areas = self
            .cortical_areas
            .iter()
            .map(|(id, (area, _))| {
                (
                    *id,
                    AreaToRefresh {
                        region: area.parent_region,
                        coding: area.unit_area.map(|unit_area| unit_area.coding()),
                    },
                )
            })
            .collect();
        let wires = self.judged_connections();
        let root = &mut self.root_brain_region.0;
        let root_id = root.hierarchy.root_id;
        let regions = core::iter::once(RegionToRefresh {
            id: root_id,
            parent: None,
            ports: &mut root.ports,
        })
        .chain(self.inner_brain_regions.iter_mut().map(|(id, (region, _))| RegionToRefresh {
            id: *id,
            parent: Some(region.hierarchy.parent_region),
            ports: &mut region.ports,
        }))
        .collect();
        port_refresh::refresh_ports(regions, &areas, &wires);
    }

    /// Replaces the lists of ports of a region, states signal types of its member ports, or takes stated ones back. All or nothing. An
    /// area that is taken off both lists loses its signal type
    pub(in crate::feagi_genome) fn edit_region_ports(&mut self, region: &BrainRegionID, edit: RegionPortsEdit) -> Result<(), EditRegionPortsError> {
        use EditRegionPortsError as Error;
        let mut board = self.board();
        let before = board.violations();
        let listed = board.regions.get_mut(region).ok_or(Error::RegionNotFound(*region))?;
        let listed_before: Vec<CorticalIdentifier> = listed.inputs.iter().chain(&listed.outputs).copied().collect();
        let merged = RegionPorts::new(
            edit.inputs.unwrap_or_else(|| listed.inputs.clone()),
            edit.outputs.unwrap_or_else(|| listed.outputs.clone()),
            Vec::new(),
        );
        listed.inputs = merged.inputs().to_vec();
        listed.outputs = merged.outputs().to_vec();

        let ports = board.effective_ports();
        let (inputs, outputs) = &ports[region];
        for (list, kept, side) in [(merged.inputs(), inputs, "input"), (merged.outputs(), outputs, "output")] {
            if let Some(area) = list.iter().find(|area| !kept.contains(area)) {
                return Err(Error::NotAPort(error_words(format_args!(
                    "Designated area {} is neither in brain region {} nor an {side} port of one of its direct child regions",
                    board.area_label(area),
                    board.region_label(region)
                ))));
            }
        }
        board.check_added_since(&before)?;
        let is_listed = |area: &CorticalIdentifier| merged.inputs().contains(area) || merged.outputs().contains(area);
        for (area, _) in edit.signals.iter().filter(|(_, signal)| signal.is_some()) {
            let (name, region_name) = (board.area_label(area), board.region_label(region));
            if !is_listed(area) {
                return Err(Error::NotDesignated(error_words(format_args!(
                    "Cannot set port_encoding for area {name}: it is not a designated input or output of brain region {region_name}"
                ))));
            }
            if !board.areas.get(area).is_some_and(|area| area.region == *region) {
                return Err(Error::ExportedPort(error_words(format_args!(
                    "Cannot set port_encoding for area {name}: it is an exported port of brain region {region_name}; set it on the child region that owns it"
                ))));
            }
        }

        let Some(stored) = self.region_ports_mut(region) else {
            return Err(Error::RegionNotFound(*region));
        };
        for area in listed_before.iter().filter(|area| !is_listed(area)) {
            stored.take_signal(area);
        }
        stored.set_lists(merged.inputs().to_vec(), merged.outputs().to_vec());
        for (area, signal) in edit.signals {
            match signal {
                Some(signal) => stored.set_signal(
                    area,
                    PortSignal {
                        source: PortSignalSource::Author,
                        ..signal
                    },
                ),
                None => {
                    if stored.signal(&area).is_some_and(|signal| signal.source == PortSignalSource::Author) {
                        stored.take_signal(&area);
                    }
                }
            }
        }
        self.refresh_ports();
        Ok(())
    }

    /// The ports of every region
    pub(in crate::feagi_genome) fn region_port_views(&self) -> HashMap<BrainRegionID, RegionPortView> {
        let board = self.board();
        let ports_of = |id: &BrainRegionID| {
            if id == self.get_root_brain_region_id() {
                Some(&self.root_brain_region.0.ports)
            } else {
                self.inner_brain_regions.get(id).map(|(region, _)| &region.ports)
            }
        };
        let mut crossing: HashMap<BrainRegionID, (HashSet<CorticalIdentifier>, HashSet<CorticalIdentifier>)> = HashMap::new();
        for (source, destination) in self.all_connections() {
            let (Some(from), Some(to)) = (board.areas.get(&source), board.areas.get(&destination)) else {
                continue;
            };
            if from.region != to.region {
                crossing.entry(to.region).or_default().0.insert(destination);
                crossing.entry(from.region).or_default().1.insert(source);
            }
        }
        let in_order = |areas: HashSet<CorticalIdentifier>| {
            let mut areas: Vec<CorticalIdentifier> = areas.into_iter().collect();
            areas.sort_by_key(|area| area.to_bytes());
            areas
        };
        board
            .regions
            .keys()
            .filter_map(|id| {
                let ports = ports_of(id)?;
                let (inputs, outputs) = crossing.remove(id).unwrap_or_default();
                let listed: HashSet<CorticalIdentifier> = ports.inputs().iter().chain(ports.outputs()).copied().collect();
                let signals = in_order(listed)
                    .into_iter()
                    .filter_map(|area| {
                        // The owner is the region the area is in, which each region between lists
                        let owner = board.areas.get(&area)?.region;
                        ports_of(&owner)?.signal(&area).map(|signal| (area, *signal))
                    })
                    .collect();
                let view = RegionPortView {
                    inputs: in_order(inputs),
                    outputs: in_order(outputs),
                    designated_inputs: ports.inputs().to_vec(),
                    designated_outputs: ports.outputs().to_vec(),
                    signals,
                };
                Some((*id, view))
            })
            .collect()
    }
}
