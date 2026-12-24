//! The size of a block as the old interface gave it: that of the input and output plates the Brain Visualizer draws for
//! the block's ports, side by side

use feagi_genome::basis::brain_region_ports::PortSizes;

// Staging's measures of the plates. Fixed types, as the old reply has them
const EMPTY_PLATE: i32 = 5;
const PLATE_AREA_BUFFER: i32 = 8;
const PLATE_MARGIN: i32 = 2;
const PLATE_GAP: i32 = 1;

pub(crate) fn circuit_size(ports: &PortSizes) -> [i32; 3] {
    let [input_width, input_depth] = plate(&ports.inputs);
    let [output_width, output_depth] = plate(&ports.outputs);
    let width = input_width.saturating_add(PLATE_GAP).saturating_add(output_width);
    [width, 1, input_depth.max(output_depth)]
}

/// Width and depth of one plate
fn plate(areas: &[[u32; 3]]) -> [i32; 2] {
    let (mut width, mut depth, mut count) = (0i32, 0i32, 0i32);
    for [x, _, z] in areas {
        let [x, z] = [x, z].map(|size| i32::try_from(*size).unwrap_or(i32::MAX));
        width = width.saturating_add(x);
        depth = depth.max(z);
        count = count.saturating_add(1);
    }
    if count == 0 {
        return [EMPTY_PLATE, EMPTY_PLATE];
    }
    let gaps = (count - 1).saturating_mul(PLATE_AREA_BUFFER);
    let width = width.saturating_add(gaps).saturating_add(2 * PLATE_MARGIN);
    [width, depth.saturating_add(2 * PLATE_MARGIN)]
}
