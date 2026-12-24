//! A stored genome as a block that can be added to a running one

use crate::basis::brain_region_ports::RegionPorts;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::data::genomes::storage::GenomeStorageLite;
use crate::basis::brain_region_ports::PortSizes;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_connectome::connectome_basis::neuron_layout::CorticalLayoutContextEnum;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;

impl<FIQ: FeagiIndexQuantization> GenomeStorageLite<FIQ> {
    /// The port areas of the region that becomes the new one when this block is added
    pub(crate) fn port_sizes(&self) -> PortSizes {
        let root = *self.root_brain_region.get_root_id();
        let mut below_root = self.inner_brain_regions.values().filter(|region| region.hierarchy.parent_region == root);
        // More than one region gets a new one above them, which has no ports
        let ports = match (below_root.next(), below_root.next()) {
            (Some(top), None) => Some(&top.ports),
            _ => None,
        };
        let sizes = |ports: &[CorticalIdentifier]| {
            ports
                .iter()
                .filter_map(|id| self.cortical_areas.get(id))
                .filter_map(|area| match area.neurogenesis.get_layout_cortical_context::<FIQ>() {
                    CorticalLayoutContextEnum::Voxel(dimensions) => {
                        Some([0, 1, 2].map(|axis| u32::try_from(dimensions.as_slice()[axis].quant_to_u64_unchecked()).unwrap_or(u32::MAX)))
                    }
                    _ => None,
                })
                .collect()
        };
        PortSizes {
            inputs: sizes(ports.map(RegionPorts::inputs).unwrap_or_default()),
            outputs: sizes(ports.map(RegionPorts::outputs).unwrap_or_default()),
        }
    }
}
