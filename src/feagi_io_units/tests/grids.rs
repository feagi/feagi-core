//! The grid coder and the text coder: values on a lattice, and one token as bits along Z.

use core::num::NonZeroU16;

use crate::feagi_io_units::coders::text::MAX_TEXT_DEPTH;
use crate::feagi_io_units::{
    AreaCoder, CoderError, CorticalUnitSpawnRequest, GridLayout, MotorUnit, SensorUnit, SinkFull, TextLayout, Unit, UnitCoder, Voxel,
};

fn channels(n: u16) -> NonZeroU16 {
    NonZeroU16::new(n).expect("not 0")
}

fn grid(n: u16, width: u32, height: u32, depth: u32) -> GridLayout {
    GridLayout::new(channels(n), width, height, depth).expect("layout")
}

fn text(n: u16, depth: u32) -> TextLayout {
    TextLayout::new(channels(n), depth).expect("layout")
}

type Placed = Vec<(u32, u32, u32, f32)>;

fn placed(v: &Voxel) -> (u32, u32, u32, f32) {
    let [x, y, z] = v.xyz();
    (x, y, z, v.strength_value())
}

fn encode_grid(l: &GridLayout, channel: u16, values: &[f32]) -> Result<Placed, CoderError> {
    let mut out = vec![];
    l.encode(channel, values, |v| {
        out.push(placed(&v));
        Ok(())
    })?;
    Ok(out)
}

fn encode_text(l: &TextLayout, channel: u16, token: u32) -> Result<Placed, CoderError> {
    let mut out = vec![];
    l.encode(channel, token, |v| {
        out.push(placed(&v));
        Ok(())
    })?;
    Ok(out)
}

//region Grid Encode

#[test]
fn values_give_voxels_with_x_slowest_then_y_then_z() {
    let l = grid(1, 2, 2, 2);
    let values: Vec<f32> = (1..=8).map(|k| k as f32 / 10.0).collect();
    let placed = encode_grid(&l, 0, &values).unwrap();
    let places: Vec<_> = placed.iter().map(|p| (p.0, p.1, p.2)).collect();
    assert_eq!(
        places,
        [(0, 0, 0), (0, 0, 1), (0, 1, 0), (0, 1, 1), (1, 0, 0), (1, 0, 1), (1, 1, 0), (1, 1, 1)]
    );
    let strengths: Vec<f32> = placed.iter().map(|p| p.3).collect();
    assert_eq!(strengths, values);
}

#[test]
fn the_grid_of_a_channel_starts_at_its_own_columns() {
    let l = grid(3, 4, 1, 1);
    assert_eq!(encode_grid(&l, 2, &[0.0, 0.5, 0.0, 0.0]).unwrap(), [(9, 0, 0, 0.5)]);
    assert_eq!(encode_grid(&l, 3, &[0.0; 4]), Err(CoderError::UnknownChannel { channel: 3 }));
}

#[test]
fn the_smallest_size_is_left_out_and_strengths_are_kept_in_the_limits() {
    let l = grid(1, 11, 1, 1);
    let values = [
        0.0001,
        0.0001f32.next_up(),
        -0.0001,
        (-0.0001f32).next_down(),
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        2.0,
        -3.0,
        1.0,
        -1.0,
    ];
    let placed = encode_grid(&l, 0, &values).unwrap();
    let kept: Vec<(u32, f32)> = placed.iter().map(|p| (p.0, p.3)).collect();
    assert_eq!(
        kept,
        [
            (1, 0.0001f32.next_up()),
            (3, (-0.0001f32).next_down()),
            (5, 1.0),
            (6, -1.0),
            (7, 1.0),
            (8, -1.0),
            (9, 1.0),
            (10, -1.0)
        ]
    );
}

#[test]
fn a_grid_of_another_length_is_an_error_and_a_full_sink_is_not_a_panic() {
    let l = grid(1, 2, 2, 1);
    assert_eq!(encode_grid(&l, 0, &[0.5; 3]), Err(CoderError::WrongGridLength { expected: 4, got: 3 }));
    assert_eq!(encode_grid(&l, 0, &[0.5; 5]), Err(CoderError::WrongGridLength { expected: 4, got: 5 }));
    let mut taken = 0;
    let result = l.encode(0, &[0.5; 4], |_| {
        taken += 1;
        if taken > 2 {
            Err(SinkFull)
        } else {
            Ok(())
        }
    });
    assert_eq!(result, Err(CoderError::SinkFull));
}

#[test]
fn layouts_that_cannot_be_are_refused() {
    let n = channels(2);
    assert_eq!(GridLayout::new(n, 0, 1, 1).err(), Some(CoderError::BadLayout));
    assert_eq!(GridLayout::new(n, 1, 0, 1).err(), Some(CoderError::BadLayout));
    assert_eq!(GridLayout::new(n, 1, 1, 0).err(), Some(CoderError::NoDepth));
    assert_eq!(GridLayout::new(n, 1 << 16, 1 << 16, 1).err(), Some(CoderError::AreaTooLarge));
    assert_eq!(GridLayout::new(n, u32::MAX, 1, 1).err(), Some(CoderError::AreaTooLarge));
    let l = grid(2, 3, 4, 5);
    assert_eq!((l.values(), l.values_total(), l.scratch_columns()), (60, 120, 0));
}

//endregion

//region Grid Decode

struct Run {
    grids: Vec<f32>,
    changed: Vec<bool>,
}

impl Run {
    fn new(l: &GridLayout, fill: f32) -> Self {
        Self {
            grids: vec![fill; l.values_total()],
            changed: vec![false; usize::from(l.channels().get())],
        }
    }

    fn decode(&mut self, l: &GridLayout, voxels: &[Voxel]) {
        l.decode(voxels.iter(), &mut self.grids, &mut self.changed).expect("decodes");
    }
}

#[test]
fn a_voxel_lands_where_x_slowest_then_y_then_z_puts_it() {
    let l = grid(2, 2, 3, 2);
    let mut run = Run::new(&l, 0.0);
    // channel 1, column 1, y 2, z 1: index (1 * 3 + 2) * 2 + 1 = 11 in the second grid
    run.decode(&l, &[Voxel::new(3, 2, 1, 0.25)]);
    assert_eq!(run.grids[12 + 11], 0.25);
    assert_eq!(run.grids.iter().filter(|v| **v != 0.0).count(), 1);
    assert_eq!(run.changed, [false, true]);
}

#[test]
fn voxels_outside_are_skipped_and_strengths_are_kept_in_the_limits() {
    let l = grid(1, 2, 2, 2);
    let mut run = Run::new(&l, 7.0);
    run.decode(
        &l,
        &[
            Voxel::new(2, 0, 0, 1.0),
            Voxel::new(0, 2, 0, 1.0),
            Voxel::new(0, 0, 2, 1.0),
            Voxel::new(u32::MAX, u32::MAX, u32::MAX, 1.0),
        ],
    );
    assert!(run.grids.iter().all(|v| *v == 7.0) && run.changed == [false]);
    run.decode(
        &l,
        &[Voxel::new(0, 0, 0, 5.0), Voxel::new(0, 0, 1, -5.0), Voxel::new(0, 1, 0, f32::INFINITY)],
    );
    assert_eq!(run.grids, [1.0, -1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
}

#[test]
fn a_strength_of_zero_is_not_skipped_and_a_later_voxel_wins() {
    let l = grid(1, 2, 1, 1);
    let mut run = Run::new(&l, 9.0);
    run.decode(&l, &[Voxel::new(1, 0, 0, 0.0)]);
    assert_eq!((run.grids.clone(), run.changed.clone()), (vec![0.0, 0.0], vec![true]));
    let mut run = Run::new(&l, 9.0);
    run.decode(&l, &[Voxel::new(0, 0, 0, 0.5), Voxel::new(0, 0, 0, -0.25), Voxel::new(0, 0, 0, 0.75)]);
    assert_eq!(run.grids, [0.75, 0.0]);
}

#[test]
fn a_channel_without_voxels_keeps_its_grid_and_the_flags_are_the_callers() {
    let l = grid(2, 2, 1, 1);
    let mut run = Run::new(&l, 9.0);
    run.decode(&l, &[Voxel::new(0, 0, 0, 0.5)]);
    assert_eq!((run.grids.clone(), run.changed.clone()), (vec![0.5, 0.0, 9.0, 9.0], vec![true, false]));
    // the same burst in a second part does not clear what the first wrote
    run.decode(&l, &[Voxel::new(1, 0, 0, 0.25)]);
    assert_eq!(run.grids, [0.5, 0.25, 9.0, 9.0]);
    // an empty burst changes nothing
    run.decode(&l, &[]);
    assert_eq!(run.grids, [0.5, 0.25, 9.0, 9.0]);
    // the next burst: the caller clears the flags, and the first voxel clears again
    run.changed.iter_mut().for_each(|flag| *flag = false);
    run.decode(&l, &[Voxel::new(0, 0, 0, 0.75)]);
    assert_eq!(run.grids, [0.75, 0.0, 9.0, 9.0]);
}

#[test]
fn a_decoded_grid_encodes_back_to_the_voxels_it_came_from() {
    let l = grid(2, 3, 2, 2);
    let mut run = Run::new(&l, 0.0);
    let voxels: Vec<Voxel> = [(0, 0, 0, 0.5), (1, 1, 1, -0.5), (3, 0, 1, 0.25), (5, 1, 0, 1.0)]
        .into_iter()
        .map(|(x, y, z, s)| Voxel::new(x, y, z, s))
        .collect();
    run.decode(&l, &voxels);
    let per = l.values();
    let mut back = vec![];
    for channel in 0..2u16 {
        back.extend(encode_grid(&l, channel, &run.grids[usize::from(channel) * per..][..per]).unwrap());
    }
    let mut want: Placed = voxels.iter().map(|v| (v.xyz()[0], v.xyz()[1], v.xyz()[2], v.strength_value())).collect();
    want.sort_by_key(|p| (p.0, p.1, p.2));
    assert_eq!(back, want);
}

#[test]
fn a_request_gives_the_grid_layout_of_each_unit() {
    let sizes = [
        (Unit::Sensor(SensorUnit::MiscInput), (8, 8, 1)),
        (Unit::Sensor(SensorUnit::DepthMap), (64, 64, 1)),
        (Unit::Sensor(SensorUnit::ObjectSegmentationInput), (32, 32, 1)),
        (Unit::Motor(MotorUnit::MiscOutput), (8, 8, 1)),
        (Unit::Motor(MotorUnit::ObjectSegmentationOutput), (32, 32, 1)),
    ];
    for (unit, (width, height, depth)) in sizes {
        let UnitCoder::Areas(coders) = CorticalUnitSpawnRequest::new(unit)
            .with_channels(channels(3))
            .check()
            .unwrap()
            .coder()
            .unwrap()
        else {
            panic!("areas")
        };
        assert_eq!(coders.get(0), Some(&AreaCoder::Grid(grid(3, width, height, depth))), "{unit:?}");
    }
    // another size: a misc grid is up to 1024 on every side
    let request = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::MiscInput))
        .with_channel_size(0, [3, 5, 7])
        .unwrap();
    let UnitCoder::Areas(coders) = request.check().unwrap().coder().unwrap() else {
        panic!("areas")
    };
    assert_eq!(coders.get(0), Some(&AreaCoder::Grid(grid(1, 3, 5, 7))));
}

//endregion

//region Text

#[test]
fn the_value_is_the_token_plus_one_with_the_largest_bit_at_z_zero() {
    let l = text(1, 4);
    // token 7 is the value 8 = 1000
    assert_eq!(encode_text(&l, 0, 7).unwrap(), [(0, 0, 0, 1.0)]);
    // token 0 is the value 1 = 0001
    assert_eq!(encode_text(&l, 0, 0).unwrap(), [(0, 0, 3, 1.0)]);
    // token 4 is the value 5 = 0101
    assert_eq!(encode_text(&l, 0, 4).unwrap(), [(0, 0, 1, 1.0), (0, 0, 3, 1.0)]);
    // the largest token of the depth is the value 1111
    assert_eq!(encode_text(&l, 0, 14).unwrap().len(), 4);
}

#[test]
fn a_token_that_does_not_fit_is_an_error_at_every_depth() {
    for depth in 1..=MAX_TEXT_DEPTH {
        let l = text(1, depth);
        let largest = if depth == 32 { u32::MAX - 1 } else { (1u32 << depth) - 2 };
        assert!(encode_text(&l, 0, largest).is_ok(), "depth {depth}");
        if depth < 32 {
            assert_eq!(encode_text(&l, 0, largest + 1), Err(CoderError::TokenOutOfRange), "depth {depth}");
        }
        assert_eq!(encode_text(&l, 0, u32::MAX), Err(CoderError::TokenOutOfRange), "depth {depth}");
    }
}

#[test]
fn a_channel_of_text_starts_at_its_own_column() {
    let l = text(3, 2);
    assert_eq!(encode_text(&l, 2, 0).unwrap(), [(2, 0, 1, 1.0)]);
    assert_eq!(encode_text(&l, 3, 0), Err(CoderError::UnknownChannel { channel: 3 }));
}

#[test]
fn text_layouts_take_a_depth_of_one_to_thirty_two() {
    assert_eq!(TextLayout::new(channels(1), 0).err(), Some(CoderError::NoDepth));
    assert_eq!(
        TextLayout::new(channels(1), 33).err(),
        Some(CoderError::TooDeep { depth: 33, largest: 32 })
    );
    assert!(TextLayout::new(channels(1), 1).is_ok() && TextLayout::new(channels(1), 32).is_ok());
}

#[test]
fn every_token_comes_back_at_every_depth() {
    for depth in 1..=MAX_TEXT_DEPTH {
        let l = text(2, depth);
        let largest = if depth == 32 { u32::MAX - 1 } else { (1u32 << depth) - 2 };
        let tokens = [0, 1, 2, 3, 100, 70_000, largest.saturating_sub(1), largest].map(|t: u32| t.min(largest));
        for token in tokens {
            let voxels: Vec<Voxel> = encode_text(&l, 1, token)
                .unwrap()
                .into_iter()
                .map(|(x, y, z, s)| Voxel::new(x, y, z, s))
                .collect();
            let (mut tokens, mut changed) = (vec![None; 2], vec![false; 2]);
            l.decode(voxels.iter(), &mut tokens, &mut changed).unwrap();
            assert_eq!(
                (tokens, changed),
                (vec![None, Some(token)], vec![false, true]),
                "depth {depth} token {token}"
            );
        }
    }
}

#[test]
fn a_strength_above_zero_is_a_set_bit_and_anything_else_is_not() {
    let l = text(1, 4);
    for (strength, token) in [
        (0.001, Some(7)),
        (1.0, Some(7)),
        (255.0, Some(7)),
        (0.0, None),
        (-1.0, None),
        (f32::NAN, None),
    ] {
        let (mut tokens, mut changed) = (vec![Some(3)], vec![false]);
        l.decode([Voxel::new(0, 0, 0, strength)].iter(), &mut tokens, &mut changed).unwrap();
        assert_eq!((tokens, changed), (vec![token], vec![true]), "strength {strength}");
    }
}

#[test]
fn a_later_voxel_wins_and_a_channel_with_voxels_but_no_bit_has_no_token() {
    let l = text(1, 4);
    let (mut tokens, mut changed) = (vec![None], vec![false]);
    l.decode(
        [Voxel::new(0, 0, 0, 1.0), Voxel::new(0, 0, 3, 1.0), Voxel::new(0, 0, 0, 0.0)].iter(),
        &mut tokens,
        &mut changed,
    )
    .unwrap();
    // only the bit of Z 3 is left: the value 1, the token 0
    assert_eq!(tokens, [Some(0)]);
    let (mut tokens, mut changed) = (vec![Some(5)], vec![false]);
    l.decode([Voxel::new(0, 0, 1, -1.0)].iter(), &mut tokens, &mut changed).unwrap();
    assert_eq!((tokens, changed), (vec![None], vec![true]));
}

#[test]
fn voxels_outside_are_skipped() {
    let l = text(2, 4);
    let (mut tokens, mut changed) = (vec![Some(5), Some(6)], vec![false; 2]);
    let outside = [
        Voxel::new(2, 0, 0, 1.0),
        Voxel::new(0, 1, 0, 1.0),
        Voxel::new(0, 0, 4, 1.0),
        Voxel::new(u32::MAX, 0, 0, 1.0),
    ];
    l.decode(outside.iter(), &mut tokens, &mut changed).unwrap();
    assert_eq!((tokens, changed), (vec![Some(5), Some(6)], vec![false, false]));
}

/// A channel without voxels keeps its token. The first voxel starts the value from nothing, once
/// per burst: the flags are the caller's, who may hand over one burst in several parts.
#[test]
fn silence_keeps_the_token_and_the_flags_are_the_callers() {
    let l = text(2, 4);
    let (mut tokens, mut changed) = (vec![Some(5), Some(6)], vec![false; 2]);
    l.decode([].iter(), &mut tokens, &mut changed).unwrap();
    assert_eq!((tokens.clone(), changed.clone()), (vec![Some(5), Some(6)], vec![false; 2]));
    // one burst in two parts, each with a bit of the value 1010 = token 9
    l.decode([Voxel::new(1, 0, 0, 1.0)].iter(), &mut tokens, &mut changed).unwrap();
    assert_eq!((tokens.clone(), changed.clone()), (vec![Some(5), Some(7)], vec![false, true]));
    l.decode([Voxel::new(1, 0, 2, 1.0)].iter(), &mut tokens, &mut changed).unwrap();
    assert_eq!((tokens.clone(), changed.clone()), (vec![Some(5), Some(9)], vec![false, true]));
    // the next burst starts from nothing again
    changed.iter_mut().for_each(|flag| *flag = false);
    l.decode([Voxel::new(1, 0, 3, 1.0)].iter(), &mut tokens, &mut changed).unwrap();
    assert_eq!(tokens, [Some(5), Some(0)]);
}

#[test]
fn a_request_gives_the_text_layout_of_each_unit() {
    for unit in [Unit::Sensor(SensorUnit::TextInput), Unit::Motor(MotorUnit::TextOutput)] {
        for depth in [1, 16, 32] {
            let request = CorticalUnitSpawnRequest::new(unit)
                .with_channels(channels(3))
                .with_channel_size(0, [1, 1, depth])
                .unwrap();
            let UnitCoder::Areas(coders) = request.check().unwrap().coder().unwrap() else {
                panic!("areas")
            };
            assert_eq!(coders.get(0), Some(&AreaCoder::Text(text(3, depth))), "{unit:?} depth {depth}");
        }
        let UnitCoder::Areas(coders) = CorticalUnitSpawnRequest::new(unit).check().unwrap().coder().unwrap() else {
            panic!("areas")
        };
        assert_eq!(coders.get(0), Some(&AreaCoder::Text(text(1, 16))), "{unit:?} default");
    }
}

//endregion
