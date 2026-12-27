//! Where a new area goes if another one is at the position asked for

use super::GenomeDesigner;
use crate::feagi_genome::data::containers::GenomeObjectCoordinate3D;
use crate::feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantization;
use std::collections::HashSet;

/// `asked`, or if that position is taken, the first free one a whole number of steps along +x, a step being the width of the new
/// area and a fifth of it, rounded up. Only an equal position is taken: areas may still overlap, as in the old core
pub(in crate::feagi_genome) fn free_position(
    asked: GenomeObjectCoordinate3D,
    width: impl Into<i64>,
    taken: &HashSet<GenomeObjectCoordinate3D>,
) -> GenomeObjectCoordinate3D {
    let width = width.into().max(1);
    let step = width.wrapping_add(width / 5 + i64::from(width % 5 != 0));
    let mut position = asked;
    while taken.contains(&position) {
        let [x, y, z] = *position.as_data_slice();
        // Wraps, as a sum that stayed at the largest number would never get past an area there
        position = GenomeObjectCoordinate3D::new_from_array([x.wrapping_add(step), y, z]);
    }
    position
}

impl<FIQ: FeagiIndexQuantization> GenomeDesigner<FIQ> {
    /// The positions of the areas of every region
    pub(in crate::feagi_genome) fn taken_positions(&self) -> HashSet<GenomeObjectCoordinate3D> {
        self.cortical_areas.values().map(|(area, _)| area.positioning.position_3d).collect()
    }
}

#[cfg(test)]
#[test]
fn a_taken_position_at_the_largest_number_is_left() {
    let last = GenomeObjectCoordinate3D::new_from_array([i64::MAX, 0, 0]);
    assert_eq!(*free_position(last, 1, &HashSet::from([last])).as_data_slice(), [i64::MIN + 1, 0, 0]);
}
