//! A stored genome as a block that can be added to a running one

use crate::basis::brain_region_ports::RegionPorts;
use crate::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::data::genomes::storage::GenomeStorageLite;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_connectome::connectome_basis::neuron_layout::CorticalLayoutContextEnum;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;

// Staging's measures of the plates the Brain Visualizer draws for the ports of a region. Fixed types, as the old reply has them
const EMPTY_PLATE: i32 = 5;
const PLATE_AREA_BUFFER: i32 = 8;
const PLATE_MARGIN: i32 = 2;
const PLATE_GAP: i32 = 1;

impl<FIQ: FeagiIndexQuantization> GenomeStorageLite<FIQ> {
    /// The size of the input and output plates, side by side, of the region that becomes the new one when this block is added
    pub(crate) fn circuit_size(&self) -> [i32; 3] {
        let root = *self.root_brain_region.get_root_id();
        let mut below_root = self.inner_brain_regions.values().filter(|region| region.hierarchy.parent_region == root);
        // More than one region gets a new one above them, which has no ports
        let ports = match (below_root.next(), below_root.next()) {
            (Some(top), None) => Some(&top.ports),
            _ => None,
        };
        let plate = |ports: &[CorticalIdentifier]| {
            let (mut width, mut depth, mut areas) = (0i32, 0i32, 0i32);
            for area in ports.iter().filter_map(|id| self.cortical_areas.get(id)) {
                let CorticalLayoutContextEnum::Voxel(dimensions) = area.neurogenesis.get_layout_cortical_context::<FIQ>() else {
                    continue;
                };
                let [x, z] = [0, 2].map(|axis| i32::try_from(dimensions.as_slice()[axis].quant_to_u64_unchecked()).unwrap_or(i32::MAX));
                width = width.saturating_add(x);
                depth = depth.max(z);
                areas = areas.saturating_add(1);
            }
            if areas == 0 {
                return [EMPTY_PLATE, EMPTY_PLATE];
            }
            let gaps = (areas - 1).saturating_mul(PLATE_AREA_BUFFER);
            let width = width.saturating_add(gaps).saturating_add(2 * PLATE_MARGIN);
            [width, depth.saturating_add(2 * PLATE_MARGIN)]
        };
        let [input_width, input_depth] = plate(ports.map(RegionPorts::inputs).unwrap_or_default());
        let [output_width, output_depth] = plate(ports.map(RegionPorts::outputs).unwrap_or_default());
        let width = input_width.saturating_add(PLATE_GAP).saturating_add(output_width);
        [width, 1, input_depth.max(output_depth)]
    }
}
