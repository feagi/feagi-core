//! U3 (decided 2026-12-20): the analog pin sensor is 1 x 1 x 10 by default and its depth goes up to
//! 1024. The old core made it 8 x 8 x 1, where every value looks the same. This file is the whole
//! test of that change, so it can be taken out together with the one line in `sensors.rs`.

use core::num::NonZeroU16;

use feagi_io_units::{AreaCoder, CorticalUnitSpawnRequest, RequestError, SensorUnit, Unit, UnitCoder, Voxel};

const ANALOG: Unit = Unit::Sensor(SensorUnit::AnalogGpio);

/// The Z of the voxel the pin writes for a value, through the coder a checked request gives.
fn z_of(request: CorticalUnitSpawnRequest, value: f32) -> u32 {
    let UnitCoder::Areas(coders) = request.check().expect("passes").coder().expect("coder") else {
        panic!("areas")
    };
    let Some(AreaCoder::Percentage(layout)) = coders.get(0) else {
        panic!("a percentage area")
    };
    let mut written: Vec<Voxel> = vec![];
    layout
        .encode(0, &[value], |voxel| {
            written.push(voxel);
            Ok(())
        })
        .expect("encodes");
    assert_eq!(written.len(), 1);
    written[0].xyz()[2]
}

#[test]
fn the_default_size_is_ten_levels_deep() {
    let request = CorticalUnitSpawnRequest::new(ANALOG);
    let areas: Vec<_> = request.check().expect("passes").areas(0).collect();
    assert_eq!(areas[0].size(), [1, 1, 10]);
    // 0.05, 0.15 ... 0.95 light ten different voxels, Z 9 down to Z 0
    let values: Vec<f32> = (0..10).map(|k| 0.05 + 0.1 * k as f32).collect();
    let lit: Vec<u32> = values.iter().map(|v| z_of(request, *v)).collect();
    assert_eq!(lit, [9, 8, 7, 6, 5, 4, 3, 2, 1, 0]);
}

/// With the old depth of 1 every value lights the same voxel, which was the reason for the change.
#[test]
fn the_old_depth_of_one_lights_the_same_voxel_for_all_values() {
    let request = CorticalUnitSpawnRequest::new(ANALOG).with_channel_size(0, [8, 8, 1]).expect("area 0");
    for k in 0..10 {
        assert_eq!(z_of(request, 0.05 + 0.1 * k as f32), 0);
    }
}

#[test]
fn the_depth_goes_up_to_1024_and_the_width_and_height_limits_stay() {
    let size = |size: [u32; 3]| {
        CorticalUnitSpawnRequest::new(ANALOG)
            .with_channel_size(0, size)
            .expect("area 0")
            .with_channels(NonZeroU16::MIN)
            .check()
            .map(|_| ())
    };
    assert_eq!(size([1, 1, 1024]), Ok(()));
    assert_eq!(size([1024, 1024, 1024]), Ok(()));
    assert!(matches!(
        size([1, 1, 1025]),
        Err(RequestError::SizeAboveLimit { area: 0, largest: 1024, .. })
    ));
    assert!(matches!(
        size([1025, 1, 10]),
        Err(RequestError::SizeAboveLimit { area: 0, largest: 1024, .. })
    ));
    assert!(matches!(
        size([1, 1025, 10]),
        Err(RequestError::SizeAboveLimit { area: 0, largest: 1024, .. })
    ));
    assert!(matches!(size([1, 1, 0]), Err(RequestError::SizeBelowLimit { area: 0, smallest: 1, .. })));
}
