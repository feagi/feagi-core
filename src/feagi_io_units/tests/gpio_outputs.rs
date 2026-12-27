//! The two pin motors, which the old core did not have. Every row of the table "Expected values, by hand"
//! of design section 13 is one check here.

use core::num::NonZeroU16;

use crate::feagi_io_units::{AreaCoder, Column, CorticalUnitSpawnRequest, Frames, MotorUnit, Placement, RequestError, Unit, UnitCoder, Voxel};

fn channels(n: u16) -> NonZeroU16 {
    NonZeroU16::new(n).expect("not 0")
}

fn voxels(list: &[(u32, u32, u32, f32)]) -> Vec<Voxel> {
    list.iter().map(|&(x, y, z, strength)| Voxel::new(x, y, z, strength)).collect()
}

/// The coder of the first area of a unit made from a default request.
fn coder_of(request: CorticalUnitSpawnRequest) -> AreaCoder {
    let UnitCoder::Areas(coders) = request.check().expect("passes").coder().expect("coder") else {
        panic!("areas")
    };
    *coders.get(0).expect("area 0")
}

/// What a digital pin reads from each burst, with the same buffers kept between bursts.
fn digital(n: u16, bursts: &[Vec<Voxel>]) -> Vec<Vec<bool>> {
    let request = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::DigitalGpioOutput)).with_channels(channels(n));
    let AreaCoder::Boolean(layout) = coder_of(request) else {
        panic!("an on and off area")
    };
    let (mut on, mut changed) = (vec![true; usize::from(n)], vec![false; usize::from(n)]);
    bursts
        .iter()
        .map(|burst| {
            changed.fill(false);
            layout.decode(burst.iter(), &mut on, &mut changed).expect("decodes");
            assert!(changed.iter().all(|flag| *flag), "changed in every burst");
            on.clone()
        })
        .collect()
}

/// What an analog pin reads from one burst, the first channel only.
fn analog(placement: Placement, depth: u32, burst: &[Voxel]) -> f32 {
    let request = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::AnalogGpioOutput))
        .with_placement(placement)
        .with_channel_size(0, [1, 1, depth])
        .expect("area 0");
    let AreaCoder::Percentage(layout) = coder_of(request) else {
        panic!("a percentage area")
    };
    let (mut columns, mut values, mut changed) = (vec![Column::default(); 8], [0.7_f32], [false]);
    layout.decode(burst.iter(), &mut columns, &mut values, &mut changed).expect("decodes");
    assert!(changed[0], "a pin is changed in every burst");
    values[0]
}

#[test]
fn a_digital_pin_is_on_where_its_voxel_fires() {
    let burst = voxels(&[(1, 0, 0, 1.0)]);
    assert_eq!(digital(3, &[burst, vec![]]), [[false, true, false], [false, false, false]]);
}

#[test]
fn a_digital_pin_ignores_a_voxel_of_no_strength_or_another_place() {
    for (x, y, z, strength) in [(1, 0, 0, 0.0), (1, 1, 0, 1.0), (1, 0, 1, 1.0), (3, 0, 0, 1.0)] {
        assert_eq!(digital(3, &[voxels(&[(x, y, z, strength)])]), [[false; 3]], "{x} {y} {z} {strength}");
    }
}

#[test]
fn any_strength_but_0_switches_a_digital_pin_on() {
    assert_eq!(digital(3, &[voxels(&[(1, 0, 0, -1.0), (2, 0, 0, 0.001)])]), [[false, true, true]]);
}

#[test]
fn a_digital_pin_refuses_buffers_that_are_too_short() {
    let request = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::DigitalGpioOutput)).with_channels(channels(2));
    let AreaCoder::Boolean(layout) = coder_of(request) else {
        panic!("on and off")
    };
    assert!(layout.decode([].iter(), &mut [false], &mut [false, false]).is_err());
    assert!(layout.decode([].iter(), &mut [false, false], &mut [false]).is_err());
}

#[test]
fn an_analog_pin_reads_the_rows_of_the_table() {
    let lit = |zs: &[u32]| voxels(&zs.iter().map(|z| (0, 0, *z, 1.0)).collect::<Vec<_>>());
    let linear = |zs: &[u32]| analog(Placement::Linear, 10, &lit(zs));
    assert_eq!(linear(&[0]), 1.0);
    assert_eq!(linear(&[3]), 1.0 - 3.0 / 9.0);
    assert_eq!(linear(&[9]), 0.0);
    assert_eq!(linear(&[0, 9]), 0.5);
    assert_eq!(linear(&[]), 0.0);
    let fractional = |zs: &[u32]| analog(Placement::Fractional, 10, &lit(zs));
    assert_eq!(fractional(&[0]), 0.5);
    assert_eq!(fractional(&[0, 1]), 0.75);
    assert_eq!(fractional(&[]), 0.0);
    // every voxel lit: the most fractional reaches at a depth of 10, 0.9990234
    assert_eq!(fractional(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9]), 1.0 - 1.0 / 1024.0);
}

#[test]
fn an_analog_pin_reads_exactly_0_and_1_with_linear_placement() {
    for depth in [2, 10, 256, 1024] {
        assert_eq!(analog(Placement::Linear, depth, &voxels(&[(0, 0, 0, 1.0)])), 1.0, "depth {depth}");
        assert_eq!(analog(Placement::Linear, depth, &voxels(&[(0, 0, depth - 1, 1.0)])), 0.0, "depth {depth}");
    }
}

#[test]
fn the_pins_have_the_sizes_and_places_of_the_design() {
    let area = |unit: MotorUnit| unit.definition().areas[0];
    let digital = area(MotorUnit::DigitalGpioOutput);
    assert_eq!(
        (digital.position, digital.size_default, digital.size_smallest, digital.size_largest),
        ([30, 0, -10], [1, 1, 1], [1, 1, 1], [1, 1, 1])
    );
    let analog = area(MotorUnit::AnalogGpioOutput);
    assert_eq!(
        (analog.position, analog.size_default, analog.size_smallest, analog.size_largest),
        ([50, 0, -10], [1, 1, 10], [1, 1, 1], [1, 1, 1024])
    );
    assert_eq!(MotorUnit::DigitalGpioOutput.definition().name, "Digital GPIO Output");
    assert_eq!(MotorUnit::AnalogGpioOutput.definition().name, "Analog GPIO Output");
    for unit in [MotorUnit::DigitalGpioOutput, MotorUnit::AnalogGpioOutput] {
        assert_eq!(unit.definition().firing_threshold, 1.0);
        let request = CorticalUnitSpawnRequest::new(Unit::Motor(unit)).with_frames(Frames::Incremental);
        assert!(matches!(request.check(), Err(RequestError::FramesNotAllowed { .. })), "{unit:?}");
    }
}
