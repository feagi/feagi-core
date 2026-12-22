//! Keeping the ports of the regions right. Every edit that changes mappings, memory inputs, learned mappings, membership or
//! areas ends with [`GenomeDesigner::refresh_ports`], also one that failed part way

use super::GenomeDesigner;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::data::genomes::port_refresh::{self, AreaToRefresh, RegionToRefresh};
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// Drops the listed areas that are no ports of their region any more, and works out the signal types of the others from
    /// the wiring. What a person stated stays. Doesn't ask the connectome
    pub(crate) fn refresh_ports(&mut self) {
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
        // Without the playback of the twins, which says nothing about what a port carries
        let wires: Vec<(CorticalIdentifier, CorticalIdentifier)> = self
            .mappings_voxel_to_voxel
            .iter()
            .filter(|(_, (mapping, _))| !mapping.get_mappings().is_empty())
            .map(|(id, _)| (id.source, id.destination))
            .chain(self.memory_inputs.keys().map(|id| (id.source, id.memory)))
            .chain(self.learned_mappings.keys().map(|id| (id.source, id.destination)))
            .collect();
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
}
