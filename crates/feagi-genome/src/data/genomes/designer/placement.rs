//! Where a new area goes if another one is at the position asked for

use super::GenomeDesigner;
use crate::data::containers::GenomeObjectCoordinate3D;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::collections::HashSet;

/// `asked`, or if that position is taken, the first free one a whole number of steps along +x, a step being the width of the new
/// area and a fifth of it, rounded up. Only an equal position is taken: areas may still overlap, as in the old core
pub(crate) fn free_position(asked: GenomeObjectCoordinate3D, width: u32, taken: &HashSet<GenomeObjectCoordinate3D>) -> GenomeObjectCoordinate3D {
    let width = i64::from(width.max(1));
    let step = width + (width + 4) / 5;
    let mut position = asked;
    while taken.contains(&position) {
        let [x, y, z] = *position.as_data_slice();
        position = GenomeObjectCoordinate3D::new_from_array([x.saturating_add(step), y, z]);
    }
    position
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// The positions of the areas of every region
    pub(crate) fn taken_positions(&self) -> HashSet<GenomeObjectCoordinate3D> {
        self.cortical_areas.values().map(|(area, _)| area.positioning.position_3d).collect()
    }
}
