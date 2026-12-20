//! The percentage coder, with numbers worked out from its rules.

use core::num::NonZeroU16;

use feagi_io_units::coders::percentage::{half_power, Column};
use feagi_io_units::coders::{CoderError, PercentageLayout, SinkFull, Voxel};
use feagi_io_units::coding::{Placement, ValueCount};

fn channels(n: u16) -> NonZeroU16 {
    NonZeroU16::new(n).unwrap()
}

fn layout(n: u16, values: ValueCount, signed: bool, placement: Placement, depth: u32) -> PercentageLayout {
    PercentageLayout::new(channels(n), values, signed, placement, depth).unwrap()
}

/// The voxels of one channel as (x, z), all with strength 1 and y 0.
fn encode(l: &PercentageLayout, channel: u16, values: &[f32]) -> Result<Vec<(u32, u32)>, CoderError> {
    let mut out = Vec::new();
    l.encode(channel, values, |v| {
        let [x, y, z] = v.xyz();
        assert_eq!(y, 0);
        assert_eq!(v.strength_value(), 1.0);
        out.push((x, z));
        Ok(())
    })?;
    Ok(out)
}

fn voxels(list: &[(u32, u32)]) -> Vec<Voxel> {
    list.iter().map(|&(x, z)| Voxel::new(x, 0, z, 1.0)).collect()
}

struct Run {
    columns: Vec<Column>,
    values: Vec<f32>,
    changed: Vec<bool>,
}

impl Run {
    fn new(l: &PercentageLayout, start: f32) -> Self {
        Self {
            columns: vec![Column::default(); l.scratch_columns()],
            values: vec![start; l.values_total() as usize],
            changed: vec![false; l.channels().get() as usize],
        }
    }

    fn decode(&mut self, l: &PercentageLayout, v: &[Voxel]) {
        l.decode(v.iter(), &mut self.columns, &mut self.values, &mut self.changed).unwrap();
    }
}

#[test]
fn half_power_is_exact_up_to_1100() {
    for z in 0..=1100u32 {
        assert_eq!(half_power(z).to_bits(), 0.5f32.powi(z as i32).to_bits(), "power {z}");
    }
}

#[test]
fn columns_per_channel_follows_the_rules() {
    let cols = |values, signed, placement| layout(1, values, signed, placement, 4).columns_per_channel();
    assert_eq!(cols(ValueCount::One, true, Placement::Linear), 1);
    assert_eq!(cols(ValueCount::One, true, Placement::Fractional), 2);
    assert_eq!(cols(ValueCount::Three, true, Placement::Linear), 6);
    assert_eq!(cols(ValueCount::Four, false, Placement::Fractional), 4);
    assert_eq!(cols(ValueCount::One, false, Placement::Linear), 1);
}

#[test]
fn constructor_refuses_depth_zero() {
    assert_eq!(
        PercentageLayout::new(channels(1), ValueCount::One, false, Placement::Linear, 0),
        Err(CoderError::NoDepth)
    );
}

#[test]
fn unsigned_linear_places_by_floor() {
    let l = layout(1, ValueCount::One, false, Placement::Linear, 10);
    assert_eq!(encode(&l, 0, &[1.0]).unwrap(), [(0, 0)]);
    assert_eq!(encode(&l, 0, &[0.0]).unwrap(), [(0, 9)]);
    assert_eq!(encode(&l, 0, &[0.5]).unwrap(), [(0, 5)]);
    assert_eq!(encode(&l, 0, &[0.25]).unwrap(), [(0, 7)]);
    assert_eq!(encode(&l, 0, &[0.75]).unwrap(), [(0, 2)]);
}

#[test]
fn depth_one_puts_everything_at_z_zero_and_decodes_to_one() {
    let l = layout(1, ValueCount::One, false, Placement::Linear, 1);
    for v in [0.0, 0.3, 1.0] {
        assert_eq!(encode(&l, 0, &[v]).unwrap(), [(0, 0)]);
    }
    let mut run = Run::new(&l, 0.2);
    run.decode(&l, &voxels(&[(0, 0)]));
    assert_eq!(run.values, [1.0]);
    let signed = layout(1, ValueCount::One, true, Placement::Linear, 1);
    let mut run = Run::new(&signed, 0.7);
    run.decode(&signed, &voxels(&[(0, 0)]));
    assert_eq!(run.values, [0.0]);
}

#[test]
fn values_outside_the_range_or_not_numbers_write_nothing() {
    let l = layout(1, ValueCount::Three, false, Placement::Linear, 10);
    for bad in [1.0001, -0.0001, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut written = 0;
        let result = l.encode(0, &[0.5, bad, 0.5], |_| {
            written += 1;
            Ok(())
        });
        assert_eq!(result, Err(CoderError::ValueOutOfRange { value: 1 }));
        assert_eq!(written, 0);
    }
    let signed = layout(1, ValueCount::One, true, Placement::Linear, 10);
    assert_eq!(encode(&signed, 0, &[-1.0001]), Err(CoderError::ValueOutOfRange { value: 0 }));
    assert!(encode(&signed, 0, &[-1.0]).is_ok());
    assert!(encode(&signed, 0, &[1.0]).is_ok());
}

#[test]
fn wrong_count_and_unknown_channel_are_refused() {
    let l = layout(3, ValueCount::Two, false, Placement::Linear, 10);
    assert_eq!(encode(&l, 0, &[0.5]), Err(CoderError::WrongValueCount { expected: 2, got: 1 }));
    assert_eq!(encode(&l, 0, &[]), Err(CoderError::WrongValueCount { expected: 2, got: 0 }));
    assert_eq!(encode(&l, 3, &[0.5, 0.5]), Err(CoderError::UnknownChannel { channel: 3 }));
}

#[test]
fn channels_sit_side_by_side() {
    let l = layout(3, ValueCount::Two, false, Placement::Linear, 10);
    assert_eq!(encode(&l, 2, &[1.0, 0.0]).unwrap(), [(4, 0), (5, 9)]);
    let one = layout(3, ValueCount::One, false, Placement::Linear, 10);
    assert_eq!(encode(&one, 1, &[1.0]).unwrap(), [(1, 0)]);
}

#[test]
fn a_full_sink_is_an_error_not_a_panic() {
    let l = layout(1, ValueCount::One, false, Placement::Fractional, 8);
    let mut room = 1;
    let result = l.encode(0, &[0.75], |_| {
        if room == 0 {
            return Err(SinkFull);
        }
        room -= 1;
        Ok(())
    });
    assert_eq!(result, Err(CoderError::SinkFull));
}

#[test]
fn signed_single_value_linear_puts_the_sign_along_the_depth() {
    let l = layout(1, ValueCount::One, true, Placement::Linear, 9);
    assert_eq!(encode(&l, 0, &[1.0]).unwrap(), [(0, 0)]);
    assert_eq!(encode(&l, 0, &[-1.0]).unwrap(), [(0, 8)]);
    assert_eq!(encode(&l, 0, &[0.0]).unwrap(), [(0, 4)]);
    let mut run = Run::new(&l, 0.9);
    run.decode(&l, &voxels(&[(0, 0)]));
    assert_eq!(run.values, [1.0]);
    run.decode(&l, &voxels(&[(0, 8)]));
    assert_eq!(run.values, [-1.0]);
    run.decode(&l, &voxels(&[(0, 4)]));
    assert_eq!(run.values, [0.0]);
}

#[test]
fn signed_two_columns_linear_use_the_column_of_the_sign() {
    let l = layout(2, ValueCount::Two, true, Placement::Linear, 10);
    // plus column 0, minus column 3: (1 - 0.5) * 10 = 5 and (1 - 0.25) * 10 = 7.5
    assert_eq!(encode(&l, 0, &[0.5, -0.25]).unwrap(), [(0, 5), (3, 7)]);
    // zero lights the last Z of both columns of its value
    assert_eq!(encode(&l, 1, &[0.0, 1.0]).unwrap(), [(4, 9), (5, 9), (6, 0)]);
}

/// Signed values with 2 to 4 parts are read from the columns the encoder writes. The old
/// decoder looked at other columns.
#[test]
fn signed_values_with_several_parts_are_read_from_the_encoders_columns() {
    let l = layout(2, ValueCount::Three, true, Placement::Linear, 10);
    let sent = encode(&l, 1, &[0.5, -1.0, 0.0]).unwrap();
    assert_eq!(sent, [(6, 5), (9, 0), (10, 9), (11, 9)]);
    let mut run = Run::new(&l, 0.123);
    run.decode(&l, &voxels(&sent));
    // part 0: plus z5 -> 1 - 5/(10*1); part 1: minus z0 -> -(1 - 0); part 2: both z9 -> 0.1 - 0.1
    assert_eq!(run.values[..3], [0.123, 0.123, 0.123]);
    assert_eq!(run.values[3], 1.0 - 5.0f32 / (10.0 * 1.0));
    assert_eq!(run.values[4], 0.0 - 1.0);
    assert_eq!(run.values[5], (1.0 - 9.0f32 / (10.0 * 1.0)) - (1.0 - 9.0f32 / (10.0 * 1.0)));
    assert_eq!(run.changed, [false, true]);
}

#[test]
fn unsigned_fractional_adds_halves_largest_first() {
    let l = layout(1, ValueCount::One, false, Placement::Fractional, 8);
    assert_eq!(encode(&l, 0, &[0.75]).unwrap(), [(0, 0), (0, 1)]);
    assert_eq!(encode(&l, 0, &[0.0]).unwrap(), [(0, 7)]);
    assert_eq!(encode(&l, 0, &[0.5]).unwrap(), [(0, 0)]);
    assert_eq!(encode(&l, 0, &[1.0]).unwrap().len(), 8);
    let mut run = Run::new(&l, 0.0);
    run.decode(&l, &voxels(&[(0, 0), (0, 1)]));
    assert_eq!(run.values, [0.75]);
}

/// Proven by running the old core: a fractional value in an area deeper than 149 also
/// lit every voxel from Z 149 on, because `0.5^150` is 0 in 32 bits. The voxels now stop where the
/// weight is gone.
#[test]
fn fractional_in_a_deep_area_stops_where_the_weight_is_gone() {
    // what the old core wrote for 0.5 at depth 200: Z 0, then Z 149 to 199
    const OLD_VOXELS: usize = 1 + 51;
    let l = layout(1, ValueCount::One, false, Placement::Fractional, 200);
    let sent = encode(&l, 0, &[0.5]).unwrap();
    assert_ne!(sent.len(), OLD_VOXELS);
    assert_eq!(sent, [(0, 0)]);
    // the smallest weight that exists, 0.5^149, is the last voxel that can be lit
    let tiny = f32::from_bits(1);
    assert_eq!(half_power(149), tiny);
    assert_eq!(encode(&l, 0, &[tiny]).unwrap(), [(0, 148)]);
    // the most a value can light is every voxel with a weight, and none without
    let all = encode(&l, 0, &[1.0]).unwrap();
    assert_eq!(all.len(), 149);
    assert!(all.iter().all(|(_, z)| *z < 149));
    // signed fractional columns stop the same way
    let signed = layout(1, ValueCount::One, true, Placement::Fractional, 200);
    assert_eq!(encode(&signed, 0, &[-0.5]).unwrap(), [(1, 0)]);
    // zero still lights the last voxel, which is deeper than 149 and is not a weight
    assert_eq!(encode(&l, 0, &[0.0]).unwrap(), [(0, 199)]);
}

#[test]
fn signed_fractional_takes_the_minus_column_from_one_running_sum() {
    let l = layout(1, ValueCount::One, true, Placement::Fractional, 8);
    assert_eq!(encode(&l, 0, &[-0.75]).unwrap(), [(1, 0), (1, 1)]);
    assert_eq!(encode(&l, 0, &[0.0]).unwrap(), [(0, 7), (1, 7)]);
    let mut run = Run::new(&l, 0.0);
    run.decode(&l, &voxels(&[(1, 0), (1, 1)]));
    assert_eq!(run.values, [-0.75]);
    // plus 0.5, minus 0.25
    run.decode(&l, &voxels(&[(1, 1), (0, 0)]));
    assert_eq!(run.values, [0.25]);
}

#[test]
fn signed_fractional_sum_runs_over_all_plus_voxels_before_the_minus_ones() {
    // 2^-1 + 2^-25 loses the small part in 32 bits when added to the large one first, and 2^-25
    // taken from 2^-1 keeps nothing, so the order shows in the last digit
    let l = layout(1, ValueCount::One, true, Placement::Fractional, 30);
    let mut run = Run::new(&l, 0.0);
    // minus voxel first in the list, plus voxels after
    run.decode(&l, &voxels(&[(1, 24), (0, 0), (0, 24)]));
    let mut expected = 0.0f32;
    expected += 0.5;
    expected += 0.5f32.powi(25);
    expected -= 0.5f32.powi(25);
    assert_eq!(run.values[0], expected);
}

#[test]
fn linear_decoding_averages_the_z_of_the_voxels() {
    let l = layout(1, ValueCount::One, false, Placement::Linear, 10);
    let mut run = Run::new(&l, 0.0);
    run.decode(&l, &voxels(&[(0, 5)]));
    assert_eq!(run.values, [1.0 - 5.0f32 / (9.0 * 1.0)]);
    run.decode(&l, &voxels(&[(0, 3), (0, 5)]));
    assert_eq!(run.values, [1.0 - 8.0f32 / (9.0 * 2.0)]);
}

#[test]
fn voxels_outside_the_area_or_silent_are_skipped() {
    let l = layout(2, ValueCount::One, false, Placement::Linear, 10);
    let mut run = Run::new(&l, 0.25);
    let skipped = [
        Voxel::new(0, 1, 3, 1.0),
        Voxel::new(0, 0, 3, 0.0),
        Voxel::new(2, 0, 3, 1.0),
        Voxel::new(0, 0, 10, 1.0),
        Voxel::new(u32::MAX, 0, 0, 1.0),
    ];
    run.decode(&l, &skipped);
    assert_eq!(run.values, [0.25, 0.25]);
    assert_eq!(run.changed, [false, false]);
}

#[test]
fn empty_input_changes_nothing() {
    let l = layout(3, ValueCount::One, false, Placement::Fractional, 10);
    let mut run = Run::new(&l, 0.6);
    run.decode(&l, &[]);
    assert_eq!(run.values, [0.6, 0.6, 0.6]);
    assert_eq!(run.changed, [false, false, false]);
}

#[test]
fn a_silent_column_keeps_its_value_over_bursts() {
    let l = layout(2, ValueCount::Three, false, Placement::Linear, 10);
    let mut run = Run::new(&l, 0.5);
    // channel 0: only the first of three values; channel 1: all three
    run.decode(&l, &voxels(&[(0, 0), (3, 9), (4, 0), (5, 9)]));
    assert_eq!(run.values, [1.0, 0.5, 0.5, 0.0, 1.0, 0.0]);
    assert_eq!(run.changed, [true, true]);
    // second burst: only channel 1's middle value, with new numbers; the rest stays
    run.changed = vec![false, false];
    run.decode(&l, &voxels(&[(4, 9)]));
    assert_eq!(run.values, [1.0, 0.5, 0.5, 0.0, 0.0, 0.0]);
    assert_eq!(run.changed, [false, true]);
}

#[test]
fn a_muscle_reads_zero_in_every_silent_burst() {
    let l = PercentageLayout::muscle(channels(2), Placement::Linear, 10).unwrap();
    assert!(l.zero_when_silent());
    let mut run = Run::new(&l, 0.9);
    run.decode(&l, &voxels(&[(1, 0)]));
    assert_eq!(run.values, [0.0, 1.0]);
    assert_eq!(run.changed, [true, true]);
    run.changed = vec![false, false];
    run.decode(&l, &[]);
    assert_eq!(run.values, [0.0, 0.0]);
    assert_eq!(run.changed, [true, true]);
}

#[test]
fn buffers_that_are_too_short_are_refused() {
    let l = layout(2, ValueCount::Two, true, Placement::Linear, 10);
    let mut columns = vec![Column::default(); 7];
    let mut values = vec![0.0; 4];
    let mut changed = vec![false; 2];
    let v: Vec<Voxel> = Vec::new();
    assert_eq!(
        l.decode(v.iter(), &mut columns, &mut values, &mut changed),
        Err(CoderError::BufferTooSmall { needed: 8 })
    );
    let mut columns = vec![Column::default(); 8];
    let mut short_values = vec![0.0; 3];
    assert_eq!(
        l.decode(v.iter(), &mut columns, &mut short_values, &mut changed),
        Err(CoderError::BufferTooSmall { needed: 4 })
    );
    let mut short_changed = vec![false; 1];
    assert_eq!(
        l.decode(v.iter(), &mut columns, &mut values, &mut short_changed),
        Err(CoderError::BufferTooSmall { needed: 2 })
    );
}

#[test]
fn voxels_at_the_deepest_z_read_as_the_last_value() {
    // A depth over the limit is refused, so no sum of Z can overflow any more
    let l = layout(1, ValueCount::One, false, Placement::Linear, 1024);
    let mut run = Run::new(&l, 0.5);
    run.decode(&l, &voxels(&[(0, 1023), (0, 1023), (0, 1023)]));
    assert_eq!(run.values, [0.0]);
    assert!(encode(&l, 0, &[0.0]).is_ok());
}

#[test]
fn depth_one_fractional_reads_one_half() {
    let l = layout(1, ValueCount::One, false, Placement::Fractional, 1);
    let mut run = Run::new(&l, 0.0);
    run.decode(&l, &voxels(&[(0, 0)]));
    assert_eq!(run.values, [0.5]);
    let signed = layout(1, ValueCount::One, true, Placement::Fractional, 1);
    let mut run = Run::new(&signed, 0.0);
    run.decode(&signed, &voxels(&[(0, 0)]));
    assert_eq!(run.values, [0.5]);
}

#[test]
fn only_a_strength_of_exactly_zero_is_silent() {
    let l = layout(1, ValueCount::One, false, Placement::Linear, 10);
    for strength in [-1.0, f32::NAN, 0.5, 255.0] {
        let mut run = Run::new(&l, 0.25);
        run.decode(&l, &[Voxel::new(0, 0, 0, strength)]);
        assert_eq!(run.values, [1.0], "strength {strength}");
    }
    let mut run = Run::new(&l, 0.25);
    run.decode(&l, &[Voxel::new(0, 0, 0, 0.0), Voxel::new(0, 0, 0, -0.0)]);
    assert_eq!(run.values, [0.25]);
}

#[test]
fn errors_print_fixed_text() {
    let text = format!("{}", CoderError::BufferTooSmall { needed: 8 });
    assert_eq!(text, "a buffer is too short, it needs 8 entries");
}

#[test]
fn the_deepest_area_ends_at_its_last_voxel() {
    for placement in [Placement::Linear, Placement::Fractional] {
        let l = layout(1, ValueCount::One, false, placement, 1024);
        assert_eq!(encode(&l, 0, &[0.0]).unwrap(), [(0, 1023)], "{placement:?}");
    }
}
