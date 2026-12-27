use super::common;

use common::fixture;
use core::num::NonZeroU16;
use crate::feagi_io_units::{CorticalUnitSpawnRequest, Frames};

fn frames(name: &str) -> Frames {
    if name == "Absolute" {
        Frames::Absolute
    } else {
        Frames::Incremental
    }
}

#[test]
fn positions_names_and_sizes_equal_the_old_core() {
    let mut compared = 0;
    for old in fixture().units.iter().filter(|old| old.ported().is_some()) {
        let Some(unit) = old.ported() else { continue };
        for case in &old.placements {
            let what = format!(
                "{} {} row {} channels {} {}",
                old.direction, old.old_variant, case.row, case.channels, case.frames
            );
            let channels = NonZeroU16::new(case.channels).expect("channels are not 0");
            let mut request = CorticalUnitSpawnRequest::new(unit)
                .with_group(case.row)
                .with_channels(channels)
                .with_frames(frames(&case.frames));
            for (index, size) in case.sizes.iter().enumerate() {
                request = request.with_channel_size(index as u8, *size).expect("the unit has this area");
            }
            let checked = request.check().unwrap_or_else(|error| panic!("{what}: {error}"));
            let new: Vec<_> = checked.areas(case.row).collect();
            assert_eq!(new.len(), case.areas.len(), "{what}: number of areas");
            for (index, (new, old_area)) in new.iter().zip(&case.areas).enumerate() {
                assert_eq!(new.position(), old_area.position, "{what}: area {index} position");
                assert_eq!(new.name().to_string(), old_area.name, "{what}: area {index} name");
                let [width, height, depth] = case.sizes[index];
                assert_eq!(new.size(), [width * u32::from(case.channels), height, depth], "{what}: area {index} size");
                assert_eq!(new.unit_area().group(), case.row, "{what}: area {index} group");
                compared += 3;
            }

            // Without sizes the table's defaults apply, which the speed form of a pointer is not
            // U3 (2026-12-20): the analog pin sensor has a new default size, so its defaults are not the old ones
            let analog_pins_decided = old.direction == "sensor" && old.code == "agp";
            let widths_are_default = !analog_pins_decided
                && (case.frames == "Incremental" || case.sizes.iter().zip(&old.areas).all(|(size, area)| *size == area.size_default));
            if widths_are_default {
                let by_default = CorticalUnitSpawnRequest::new(unit)
                    .with_group(case.row)
                    .with_channels(channels)
                    .with_frames(frames(&case.frames))
                    .check()
                    .unwrap_or_else(|error| panic!("{what} by default: {error}"));
                assert!(by_default.areas(case.row).eq(checked.areas(case.row)), "{what}: defaults differ");
            }
        }
    }
    println!("compared {compared} positions, names and sizes");
    assert!(compared > 1000);
}
