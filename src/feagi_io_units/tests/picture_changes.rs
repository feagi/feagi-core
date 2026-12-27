//! Only the changed pixels of a picture, with numbers worked out by hand.

use core::num::NonZeroU16;
use core::ops::Range;

use crate::feagi_io_units::coders::picture::{Colours, PictureLayout, PictureShape};
use crate::feagi_io_units::{
    AreaCoder, ChangedShare, CoderError, ColourSpace, CorticalUnitSpawnRequest, GazeState, PictureChanges, Segmentation, SensorUnit, SinkFull, Unit,
    UnitCoder, Voxel,
};

fn shape(width: u32, height: u32, colours: Colours) -> PictureShape {
    PictureShape::new(width, height, colours).expect("shape")
}

fn layout(shape: PictureShape, channels: u16) -> PictureLayout {
    PictureLayout::new(NonZeroU16::new(channels).expect("not 0"), shape).expect("layout")
}

fn changes(shape: PictureShape, change: core::ops::RangeInclusive<u8>) -> PictureChanges {
    PictureChanges::new(shape, change, 0.0..=1.0).expect("limits")
}

fn voxels(step: &PictureChanges, layout: &PictureLayout, channel: u16, last: Option<&[u8]>, picture: &[u8], rows: Range<u32>) -> Vec<Voxel> {
    let mut out = vec![];
    step.encode(layout, channel, last, picture, rows, |voxel| {
        out.push(voxel);
        Ok(())
    })
    .expect("encodes");
    out
}

fn pattern(bytes: usize, step: usize) -> Vec<u8> {
    (0..bytes).map(|i| ((i * step + 3) % 256) as u8).collect()
}

#[test]
fn both_ends_of_both_ranges_count() {
    let shape = shape(5, 2, Colours::Grey);
    let step = PictureChanges::new(shape, 10..=20, 0.2..=0.5).expect("limits");
    // changes of 9, 10, 20 and 21, down and up
    let last = [100u8; 10];
    let picture = [109, 110, 120, 121, 91, 90, 80, 79, 100, 100];
    assert_eq!(step.count(Some(&last), &picture, 0..2), Ok(4));
    let written = voxels(&step, &layout(shape, 1), 0, Some(&last), &picture, 0..2);
    let strengths: Vec<f32> = written.iter().map(Voxel::strength_value).collect();
    assert_eq!(strengths, [110.0, 120.0, 90.0, 80.0]);
    // fewest 2 and most 5 of 10 bytes, both allowed
    let answers = [1, 2, 5, 6].map(|changed| step.share_of(changed));
    assert_eq!(
        answers,
        [
            ChangedShare::TooSmall,
            ChangedShare::Allowed,
            ChangedShare::Allowed,
            ChangedShare::TooLarge
        ]
    );
}

#[test]
fn a_new_shape_of_the_same_length_starts_like_a_first_picture() {
    let (wide, high) = (shape(3, 2, Colours::Grey), shape(2, 3, Colours::Grey));
    let before = [200u8; 6];
    assert_eq!(changes(wide, 1..=255).count(None, &before, 0..2), Ok(6));
    // compared with the old picture nothing would have changed, and its length can't tell
    let step = changes(high, 1..=255);
    assert_eq!(step.count(Some(&before), &before, 0..3), Ok(0));
    assert_eq!(step.count(None, &before, 0..3), Ok(6));
    let places: Vec<[u32; 3]> = voxels(&step, &layout(high, 1), 0, None, &before, 0..3).iter().map(Voxel::xyz).collect();
    assert_eq!(places, [[0, 2, 0], [1, 2, 0], [0, 1, 0], [1, 1, 0], [0, 0, 0], [1, 0, 0]]);
}

#[test]
fn a_pixel_that_turned_black_is_counted_and_not_written() {
    let shape = shape(3, 1, Colours::Grey);
    let step = changes(shape, 1..=255);
    let (last, picture) = ([200u8; 3], [0, 1, 2]);
    assert_eq!(step.count(Some(&last), &picture, 0..1), Ok(3));
    let written = voxels(&step, &layout(shape, 1), 0, Some(&last), &picture, 0..1);
    assert_eq!(written, [Voxel::new(2, 0, 0, 2.0)]);
}

#[test]
fn without_a_last_the_picture_is_compared_with_black() {
    let shape = shape(4, 3, Colours::Rgb);
    let (step, layout) = (changes(shape, 5..=200), layout(shape, 1));
    let picture = pattern(36, 11);
    let black = vec![0u8; 36];
    assert_eq!(step.count(None, &picture, 0..3), step.count(Some(&black), &picture, 0..3));
    assert_eq!(
        voxels(&step, &layout, 0, None, &picture, 0..3),
        voxels(&step, &layout, 0, Some(&black), &picture, 0..3)
    );
}

#[test]
fn every_change_without_a_last_is_the_plain_picture() {
    let shape = shape(4, 3, Colours::Rgb);
    let (step, layout) = (changes(shape, 0..=255), layout(shape, 2));
    let picture = pattern(36, 1);
    for channel in 0..2 {
        let mut plain = vec![];
        layout
            .encode(channel, &picture, |voxel| {
                plain.push(voxel);
                Ok(())
            })
            .expect("encodes");
        assert_eq!(voxels(&step, &layout, channel, None, &picture, 0..3), plain);
    }
}

#[test]
fn blocks_of_rows_add_up_to_the_picture() {
    let shape = shape(3, 7, Colours::RedGreen);
    let (step, layout) = (changes(shape, 30..=255), layout(shape, 1));
    let (last, picture) = (pattern(42, 5), pattern(42, 13));
    let count = step.count(Some(&last), &picture, 0..7).expect("counts");
    let whole = voxels(&step, &layout, 0, Some(&last), &picture, 0..7);
    assert!(count > 0 && !whole.is_empty());
    for size in 1..=7u32 {
        let (mut sum, mut parts) = (0, vec![]);
        for start in (0..7).step_by(size as usize) {
            let rows = start..(start + size).min(7);
            sum += step.count(Some(&last), &picture, rows.clone()).expect("counts");
            parts.extend(voxels(&step, &layout, 0, Some(&last), &picture, rows));
        }
        assert_eq!((sum, parts), (count, whole.clone()), "blocks of {size}");
    }
}

/// Calls both functions and checks they refuse with `error` and write nothing.
fn refused(step: &PictureChanges, layout: &PictureLayout, last: Option<&[u8]>, picture: &[u8], rows: Range<u32>, error: CoderError) {
    assert_eq!(step.count(last, picture, rows.clone()), Err(error));
    let result = step.encode(layout, 0, last, picture, rows, |_| panic!("nothing may be written"));
    assert_eq!(result, Err(error));
}

#[test]
#[allow(clippy::reversed_empty_ranges)]
fn rows_outside_the_picture_are_refused_and_empty_rows_give_nothing() {
    let shape = shape(3, 4, Colours::Grey);
    let (step, layout) = (changes(shape, 0..=255), layout(shape, 1));
    let picture = [200u8; 12];
    for (start, end) in [(3, 2), (0, 5), (5, 5), (0, u32::MAX), (u32::MAX, u32::MAX), (u32::MAX, 0)] {
        refused(
            &step,
            &layout,
            None,
            &picture,
            start..end,
            CoderError::RowsOutsidePicture { start, end, height: 4 },
        );
    }
    for row in [0, 2, 4] {
        assert_eq!(step.count(None, &picture, row..row), Ok(0));
        assert!(voxels(&step, &layout, 0, None, &picture, row..row).is_empty());
    }
}

#[test]
fn wrong_input_writes_nothing() {
    let picture_shape = shape(3, 2, Colours::Grey);
    let (step, right) = (changes(picture_shape, 0..=255), layout(picture_shape, 1));
    let good = [200u8; 6];
    for length in [0usize, 5, 7] {
        let bad = vec![200u8; length];
        let error = CoderError::WrongPictureLength {
            expected: 6,
            got: length as u32,
        };
        refused(&step, &right, None, &bad, 0..2, error);
        refused(&step, &right, Some(&bad), &good, 0..2, error);
    }
    // the same length, another shape
    let other = layout(shape(2, 3, Colours::Grey), 1);
    assert_eq!(
        step.encode(&other, 0, None, &good, 0..2, |_| panic!("nothing")),
        Err(CoderError::BadLayout)
    );
    assert_eq!(
        step.encode(&right, 1, None, &good, 0..2, |_| panic!("nothing")),
        Err(CoderError::UnknownChannel { channel: 1 })
    );
}

#[test]
#[allow(clippy::reversed_empty_ranges)]
fn limits_that_make_no_sense_are_refused() {
    let shape = shape(3, 2, Colours::Grey);
    let refused = |change, share| assert_eq!(PictureChanges::new(shape, change, share), Err(CoderError::BadChangeRange));
    refused(5..=4, 0.0..=1.0);
    for share in [
        f32::NAN..=1.0,
        0.0..=f32::NAN,
        -0.1..=1.0,
        0.0..=1.0f32.next_up(),
        0.6..=0.5,
        0.0..=f32::INFINITY,
    ] {
        refused(0..=255, share);
    }
}

#[test]
fn a_share_of_one_is_all_bytes_of_a_very_large_picture() {
    for side in [2365, 4096] {
        let step = PictureChanges::new(shape(side, side, Colours::Rgb), 0..=255, 1.0..=1.0).expect("limits");
        let all = side * side * 3;
        assert_eq!(step.share_of(all), ChangedShare::Allowed, "{side}");
        assert_eq!(step.share_of(all - 1), ChangedShare::TooSmall, "{side}");
    }
}

#[test]
fn a_full_place_for_voxels_is_passed_on() {
    let shape = shape(3, 2, Colours::Grey);
    let mut room = 2;
    let result = changes(shape, 0..=255).encode(&layout(shape, 1), 0, None, &[200; 6], 0..2, |_| {
        if room == 0 {
            return Err(SinkFull);
        }
        room -= 1;
        Ok(())
    });
    assert_eq!(result, Err(CoderError::SinkFull));
}

#[test]
fn a_part_cut_first_is_compared_like_any_picture() {
    let mut request = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::SegmentedVision));
    for part in 0..9u8 {
        request = request.with_channel_size(part, [2, 2, 1]).expect("area");
    }
    let UnitCoder::Areas(coders) = request.check().expect("passes").coder().expect("coder") else {
        panic!("areas")
    };
    let camera = shape(6, 6, Colours::Rgb);
    let gaze = GazeState::from_numbers(0.5, 0.5, 0.5);
    let segmentation = Segmentation::new(camera, &coders, gaze, ColourSpace::Linear).expect("segmentation");
    let Some(AreaCoder::Picture(part_layout)) = coders.get(4) else {
        panic!("a picture")
    };
    let step = changes(part_layout.shape(), 1..=255);
    let (mut before, mut now) = ([0u8; 4], [0u8; 4]);
    segmentation.cut(&[50; 108], 4, &mut before).expect("cuts");
    segmentation.cut(&[90; 108], 4, &mut now).expect("cuts");
    assert_eq!(step.count(Some(&before), &now, 0..2), Ok(4));
    assert_eq!(step.count(Some(&now), &now, 0..2), Ok(0));
    assert_eq!(voxels(&step, part_layout, 0, Some(&before), &now, 0..2).len(), 4);
}
