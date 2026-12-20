//! What a voxel means and which bin gives a value, with numbers worked out from the rules.

use core::num::NonZeroU16;

use feagi_io_units::coders::{CoderError, PercentageLayout};
use feagi_io_units::coding::{Placement, ValueCount};
use feagi_io_units::inspect::{bin_for_value, voxel_meaning, KEEP_OLD_CHANNEL_FOR_SEVERAL_VALUES};

fn layout(n: u16, values: ValueCount, signed: bool, placement: Placement, depth: u32) -> PercentageLayout {
    PercentageLayout::new(NonZeroU16::new(n).unwrap(), values, signed, placement, depth).unwrap()
}

#[test]
fn unsigned_voxels_mean_their_decoded_value() {
    let l = layout(2, ValueCount::One, false, Placement::Linear, 8);
    let top = voxel_meaning(&l, 0, 0).unwrap();
    assert_eq!((top.channel, top.value, top.percent, top.unit_interval), (0, 1.0, 100.0, 1.0));
    let bottom = voxel_meaning(&l, 1, 7).unwrap();
    assert_eq!((bottom.channel, bottom.value, bottom.percent), (1, 0.0, 0.0));
    let f = layout(1, ValueCount::One, false, Placement::Fractional, 8);
    assert_eq!(voxel_meaning(&f, 0, 0).unwrap().value, 0.5);
    assert_eq!(voxel_meaning(&f, 0, 2).unwrap().value, 0.125);
}

#[test]
fn signed_voxels_mean_their_sign_and_size() {
    let along = layout(1, ValueCount::One, true, Placement::Linear, 9);
    assert_eq!(voxel_meaning(&along, 0, 0).unwrap().value, 1.0);
    let low = voxel_meaning(&along, 0, 8).unwrap();
    assert_eq!((low.value, low.percent, low.unit_interval), (-1.0, -100.0, 0.0));
    let lobes = layout(1, ValueCount::One, true, Placement::Fractional, 8);
    assert_eq!(voxel_meaning(&lobes, 0, 0).unwrap().value, 0.5);
    assert_eq!(voxel_meaning(&lobes, 1, 1).unwrap().value, -0.25);
}

#[test]
fn voxels_outside_the_area_are_refused() {
    let l = layout(2, ValueCount::One, false, Placement::Linear, 8);
    assert_eq!(voxel_meaning(&l, 2, 0), Err(CoderError::UnknownChannel { channel: 2 }));
    assert_eq!(voxel_meaning(&l, 0, 8), Err(CoderError::DepthOutOfRange { z: 8, depth: 8 }));
}

/// The old answer names the wrong channel from the second channel on for areas with several
/// values; the constant says whether that is kept.
#[test]
fn the_channel_of_a_voxel_with_several_values_follows_the_constant() {
    let l = layout(3, ValueCount::Three, false, Placement::Linear, 8);
    // column 3 is the first value of channel 1
    let channel = voxel_meaning(&l, 3, 0).unwrap().channel;
    assert_eq!(channel, if KEEP_OLD_CHANNEL_FOR_SEVERAL_VALUES { 0 } else { 1 });
    // one value per channel is right either way
    let one = layout(3, ValueCount::One, false, Placement::Linear, 8);
    assert_eq!(voxel_meaning(&one, 2, 0).unwrap().channel, 2);
    let signed = layout(3, ValueCount::One, true, Placement::Fractional, 8);
    assert_eq!(voxel_meaning(&signed, 5, 0).unwrap().channel, 2);
}

#[test]
fn linear_bins_round_halves_to_the_even_bin() {
    let l = layout(1, ValueCount::One, false, Placement::Linear, 10);
    assert_eq!(bin_for_value(&l, 1.0), Ok(0));
    assert_eq!(bin_for_value(&l, 0.0), Ok(9));
    assert_eq!(bin_for_value(&l, 0.5), Ok(4)); // 4.5
    assert_eq!(bin_for_value(&l, 0.55), Ok(4)); // 4.05
    let six = layout(1, ValueCount::One, false, Placement::Linear, 6);
    assert_eq!(bin_for_value(&six, 0.5), Ok(2)); // 2.5
    assert_eq!(bin_for_value(&six, 0.3), Ok(4)); // 3.5
    let one = layout(1, ValueCount::One, false, Placement::Linear, 1);
    assert_eq!(bin_for_value(&one, 0.3), Ok(0));
}

#[test]
fn signed_linear_bins_use_half_the_distance() {
    let l = layout(1, ValueCount::One, true, Placement::Linear, 9);
    assert_eq!(bin_for_value(&l, 1.0), Ok(0));
    assert_eq!(bin_for_value(&l, -1.0), Ok(8));
    assert_eq!(bin_for_value(&l, 0.0), Ok(4));
}

#[test]
fn fractional_bins_take_the_nearest_single_bin_and_the_lower_on_a_tie() {
    let l = layout(1, ValueCount::One, false, Placement::Fractional, 8);
    assert_eq!(bin_for_value(&l, 0.3), Ok(1)); // 0.25 is nearest
    assert_eq!(bin_for_value(&l, 0.375), Ok(0)); // 0.5 and 0.25 are equally near
    assert_eq!(bin_for_value(&l, 0.0), Ok(7));
}

#[test]
fn bins_refuse_what_has_none() {
    let two = layout(1, ValueCount::Two, true, Placement::Linear, 8);
    assert_eq!(bin_for_value(&two, 0.5), Err(CoderError::NoSingleBin));
    let fractional = layout(1, ValueCount::One, true, Placement::Fractional, 8);
    assert_eq!(bin_for_value(&fractional, 0.5), Err(CoderError::NoSingleBin));
    let l = layout(1, ValueCount::One, false, Placement::Linear, 8);
    for bad in [f64::NAN, 1.5, -0.1, f64::INFINITY] {
        assert_eq!(bin_for_value(&l, bad), Err(CoderError::TargetOutOfRange));
    }
}
