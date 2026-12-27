//! Where the areas of a new unit go: units of one kind stack in Y, and the areas of one unit
//! line up in X.

use crate::feagi_io_units::definition::{AreaDefinition, OwnPlace, UnitDefinition};
use crate::feagi_io_units::request::MAX_AREAS;

/// The smallest vertical distance between two units of one kind.
pub(in crate::feagi_io_units) const MIN_ROW_STRIDE: i32 = 20;
/// Empty voxels kept between neighbouring areas, and below the tallest area of a row.
pub(in crate::feagi_io_units) const AREA_GAP: i32 = 10;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Chain {
    Left,
    Right,
}

/// The vertical distance between one unit of a kind and the next.
pub(in crate::feagi_io_units) fn row_stride(definition: &UnitDefinition) -> i32 {
    let tallest = definition
        .areas
        .iter()
        .map(|area| i32::try_from(area.size_default[1]).unwrap_or(i32::MAX).max(1))
        .max()
        .unwrap_or(1);
    MIN_ROW_STRIDE.max(tallest.saturating_add(AREA_GAP))
}

/// The areas chain only if they all share Y and Z, and their X values only fall or only rise.
fn chain(areas: &[AreaDefinition]) -> Option<Chain> {
    let first = areas.first()?;
    if areas.len() < 2
        || areas
            .iter()
            .any(|area| area.position[1] != first.position[1] || area.position[2] != first.position[2])
    {
        return None;
    }
    if areas.windows(2).all(|pair| matches!(pair, [a, b] if b.position[0] < a.position[0])) {
        Some(Chain::Left)
    } else if areas.windows(2).all(|pair| matches!(pair, [a, b] if b.position[0] > a.position[0])) {
        Some(Chain::Right)
    } else {
        None
    }
}

/// The place of every area of the unit in row `row`. `widths` are the widths of the whole areas.
pub(in crate::feagi_io_units) fn area_positions(
    definition: &UnitDefinition,
    row: u16,
    widths: [i32; MAX_AREAS],
    own_places: [Option<OwnPlace>; MAX_AREAS],
) -> [[i32; 3]; MAX_AREAS] {
    let stride = row_stride(definition);
    let chain = chain(definition.areas);
    let mut out = [[0; 3]; MAX_AREAS];
    let mut previous: Option<(i32, i32)> = None;
    for (((slot, area), width), own) in out.iter_mut().zip(definition.areas).zip(widths).zip(own_places) {
        let width = width.max(1);
        let [table_x, table_y, table_z] = area.position;
        let (x, y) = match own {
            Some(place) => (place.x, table_y),
            None => {
                let x = match (chain, previous) {
                    (Some(Chain::Left), Some((previous_x, _))) => previous_x.saturating_sub(width).saturating_sub(AREA_GAP),
                    (Some(Chain::Right), Some((previous_x, previous_width))) => previous_x.saturating_add(previous_width).saturating_add(AREA_GAP),
                    _ => table_x,
                };
                (x, table_y.saturating_add(i32::from(row).saturating_mul(stride)))
            }
        };
        *slot = [x, y, table_z];
        previous = Some((x, width));
    }
    out
}
