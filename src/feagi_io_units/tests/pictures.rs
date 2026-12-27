//! The picture coder: bytes in rows from the top, then columns, then colours, and the voxels they make.

use core::num::NonZeroU16;

use crate::feagi_io_units::coders::picture::{Colours, PictureLayout, PictureShape};
use crate::feagi_io_units::{AreaCoder, CoderError, CorticalUnitSpawnRequest, MotorUnit, SensorUnit, SinkFull, Unit, UnitCoder, Voxel};

fn channels(n: u16) -> NonZeroU16 {
    NonZeroU16::new(n).expect("not 0")
}

fn layout(n: u16, width: u32, height: u32, colours: Colours) -> PictureLayout {
    PictureLayout::new(channels(n), PictureShape::new(width, height, colours).expect("shape")).expect("layout")
}

fn encode(l: &PictureLayout, channel: u16, picture: &[u8]) -> Result<Vec<(u32, u32, u32, f32)>, CoderError> {
    let mut out = vec![];
    l.encode(channel, picture, |v| {
        let [x, y, z] = v.xyz();
        out.push((x, y, z, v.strength_value()));
        Ok(())
    })?;
    Ok(out)
}

/// One decode of a burst. The flags start as they are given and are kept for the next call.
struct Run {
    pictures: Vec<u8>,
    changed: Vec<bool>,
}

impl Run {
    fn new(l: &PictureLayout, fill: u8) -> Self {
        Self {
            pictures: vec![fill; l.bytes_total().unwrap()],
            changed: vec![false; usize::from(l.channels().get())],
        }
    }

    fn decode(&mut self, l: &PictureLayout, voxels: &[Voxel]) {
        l.decode(voxels.iter(), &mut self.pictures, &mut self.changed).expect("decodes");
    }
}

//region Shapes

#[test]
fn colours_count_one_to_four() {
    for (count, colours) in [(1, Colours::Grey), (2, Colours::RedGreen), (3, Colours::Rgb), (4, Colours::Rgba)] {
        assert_eq!(Colours::from_count(count), Some(colours));
        assert_eq!(colours.count(), count);
    }
    assert_eq!(Colours::from_count(0), None);
    assert_eq!(Colours::from_count(5), None);
}

#[test]
fn a_shape_has_its_bytes_counted_and_refuses_what_does_not_fit() {
    assert_eq!(PictureShape::new(640, 480, Colours::Rgb).unwrap().bytes(), Ok(640 * 480 * 3));
    assert_eq!(PictureShape::new(0, 3, Colours::Rgb), Err(CoderError::BadLayout));
    assert_eq!(PictureShape::new(3, 0, Colours::Rgb), Err(CoderError::BadLayout));
    assert_eq!(PictureShape::new(u32::MAX, 2, Colours::Grey), Err(CoderError::PictureTooLarge));
    assert_eq!(PictureShape::new(65_536, 65_536, Colours::Grey), Err(CoderError::PictureTooLarge));
    // all channels side by side must fit as well
    let wide = PictureShape::new(70_000, 1, Colours::Grey).unwrap();
    assert_eq!(PictureLayout::new(channels(u16::MAX), wide), Err(CoderError::PictureTooLarge));
}

//endregion

//region Encode

#[test]
fn every_byte_above_one_gives_a_voxel_in_the_order_of_the_bytes() {
    // 2 wide, 2 high, 3 colours; rows from the top, then columns, then colours
    let l = layout(1, 2, 2, Colours::Rgb);
    let picture = [
        /* row 0, column 0 */ 0, 1, 2, /* row 0, column 1 */ 255, 0, 3, /* row 1, column 0 */ 1, 1, 1, /* row 1, column 1 */ 9,
        8, 0,
    ];
    // Y is flipped: row 0 is the top, which has the largest Y
    assert_eq!(
        encode(&l, 0, &picture).unwrap(),
        [(0, 1, 2, 2.0), (1, 1, 0, 255.0), (1, 1, 2, 3.0), (1, 0, 0, 9.0), (1, 0, 1, 8.0)]
    );
}

#[test]
fn the_picture_of_a_channel_starts_at_its_own_columns() {
    let l = layout(3, 2, 1, Colours::Grey);
    assert_eq!(encode(&l, 0, &[5, 0]).unwrap(), [(0, 0, 0, 5.0)]);
    assert_eq!(encode(&l, 1, &[0, 6]).unwrap(), [(3, 0, 0, 6.0)]);
    assert_eq!(encode(&l, 2, &[7, 8]).unwrap(), [(4, 0, 0, 7.0), (5, 0, 0, 8.0)]);
    assert_eq!(encode(&l, 3, &[7, 8]), Err(CoderError::UnknownChannel { channel: 3 }));
}

#[test]
fn every_byte_value_is_written_or_left_out_by_the_limit() {
    let l = layout(1, 256, 1, Colours::Grey);
    let picture: Vec<u8> = (0..=255).collect();
    let written = encode(&l, 0, &picture).unwrap();
    assert_eq!(written.len(), 254);
    for (x, y, z, strength) in written {
        assert_eq!((y, z), (0, 0));
        assert_eq!(strength, x as f32);
        assert!(x >= 2);
    }
}

#[test]
fn a_picture_of_another_length_is_an_error() {
    let l = layout(1, 2, 2, Colours::Rgb);
    for len in [0, 11, 13, 24] {
        assert_eq!(
            encode(&l, 0, &vec![9; len]),
            Err(CoderError::WrongPictureLength {
                expected: 12,
                got: len as u32
            })
        );
    }
}

#[test]
fn a_full_sink_is_an_error_and_not_a_panic() {
    let l = layout(1, 2, 2, Colours::Grey);
    let mut taken = 0;
    let result = l.encode(0, &[9, 9, 9, 9], |_| {
        taken += 1;
        if taken > 2 {
            Err(SinkFull)
        } else {
            Ok(())
        }
    });
    assert_eq!(result, Err(CoderError::SinkFull));
}

//endregion

//region Decode

#[test]
fn strengths_are_rounded_with_halves_up_and_clamped() {
    let l = layout(1, 1, 1, Colours::Grey);
    let read = |strength: f32| {
        let mut run = Run::new(&l, 0);
        run.decode(&l, &[Voxel::new(0, 0, 0, strength)]);
        run.pictures[0]
    };
    assert_eq!(read(0.49999997), 0);
    assert_eq!(read(0.5), 1);
    assert_eq!(read(1.5), 2);
    assert_eq!(read(254.49998), 254);
    assert_eq!(read(254.5), 255);
    assert_eq!(read(255.0), 255);
    assert_eq!(read(300.0), 255);
    assert_eq!(read(f32::INFINITY), 255);
    assert_eq!(read(f32::MAX), 255);
    assert_eq!(read(-3.0), 0);
    assert_eq!(read(f32::NEG_INFINITY), 0);
    assert_eq!(read(-0.0), 0);
    assert_eq!(read(f32::NAN), 0);
    // every k + 0.5 and both neighbours, and the same as the standard rounding
    for k in 0..=254u32 {
        let half = k as f32 + 0.5;
        assert_eq!(read(half), k as u8 + 1, "{half}");
        assert_eq!(read(half.next_down()), k as u8, "{half} below");
        assert_eq!(read(half.next_up()), k as u8 + 1, "{half} above");
    }
    for bits in (0..0x4380_0000u32).step_by(4_999) {
        let x = f32::from_bits(bits);
        assert_eq!(read(x), x.clamp(0.0, 255.0).round() as u8, "{x}");
    }
}

#[test]
fn y_is_flipped_back_and_each_channel_reads_its_own_columns() {
    let l = layout(2, 2, 2, Colours::Rgb);
    let mut run = Run::new(&l, 0);
    run.decode(&l, &[Voxel::new(0, 1, 0, 10.0), Voxel::new(3, 0, 2, 20.0)]);
    // channel 0: row 0 (the top, Y 1), column 0, colour 0; channel 1: row 1, column 1, colour 2
    assert_eq!(run.pictures[0], 10);
    assert_eq!(run.pictures[12 + 3 * 3 + 2], 20);
    assert_eq!(run.pictures.iter().filter(|b| **b != 0).count(), 2);
    assert_eq!(run.changed, [true, true]);
}

#[test]
fn voxels_outside_or_of_colours_the_shape_does_not_have_are_skipped() {
    // a greyscale picture: colours 1 and 2 stop the old core ; here they are skipped
    for colours in [Colours::Grey, Colours::RedGreen, Colours::Rgb, Colours::Rgba] {
        let l = layout(2, 3, 2, colours);
        let mut run = Run::new(&l, 7);
        let outside = [
            Voxel::new(6, 0, 0, 99.0), // X past the last channel
            Voxel::new(u32::MAX, 0, 0, 99.0),
            Voxel::new(0, 2, 0, 99.0), // Y
            Voxel::new(0, u32::MAX, 0, 99.0),
            Voxel::new(0, 0, colours.count(), 99.0), // the first colour the shape does not have, 4 for four colours
            Voxel::new(0, 0, 3, 99.0),               // colour 3 and up
            Voxel::new(0, 0, u32::MAX, 99.0),
        ];
        let outside = &outside[..];
        run.decode(&l, outside);
        assert!(run.pictures.iter().all(|b| *b == 7), "{colours:?}: a skipped voxel changed a picture");
        assert_eq!(run.changed, [false, false], "{colours:?}: a skipped voxel cleared a channel");
    }
}

#[test]
fn a_strength_of_zero_is_not_skipped() {
    let l = layout(1, 2, 1, Colours::Grey);
    let mut run = Run::new(&l, 9);
    run.decode(&l, &[Voxel::new(1, 0, 0, 0.0)]);
    // the voxel cleared the picture and wrote its 0
    assert_eq!(run.pictures, [0, 0]);
    assert_eq!(run.changed, [true]);
    let mut run = Run::new(&l, 9);
    run.decode(&l, &[Voxel::new(0, 0, 0, 5.0), Voxel::new(0, 0, 0, 0.0)]);
    assert_eq!(run.pictures, [0, 0], "a later voxel of 0 wins");
}

#[test]
fn a_later_voxel_wins() {
    let l = layout(1, 1, 1, Colours::Grey);
    let mut run = Run::new(&l, 0);
    run.decode(&l, &[Voxel::new(0, 0, 0, 5.0), Voxel::new(0, 0, 0, 200.0), Voxel::new(0, 0, 0, 77.0)]);
    assert_eq!(run.pictures, [77]);
}

#[test]
fn a_channel_without_voxels_keeps_its_picture() {
    let l = layout(3, 2, 1, Colours::Grey);
    let mut run = Run::new(&l, 9);
    run.decode(&l, &[Voxel::new(2, 0, 0, 4.0)]);
    assert_eq!(run.pictures, [9, 9, 4, 0, 9, 9]);
    assert_eq!(run.changed, [false, true, false]);
    // an empty burst changes nothing
    run.decode(&l, &[]);
    assert_eq!(run.pictures, [9, 9, 4, 0, 9, 9]);
}

/// The first voxel of a channel clears it once and sets the flag. Nothing here clears a flag:
/// the caller does, at the start of a burst, and may hand over one burst in several parts.
#[test]
fn the_first_voxel_clears_the_channel_once_and_the_flags_are_the_callers() {
    let l = layout(2, 2, 1, Colours::Grey);
    let mut run = Run::new(&l, 9);

    // one burst in two parts: the second part does not clear what the first wrote
    run.decode(&l, &[Voxel::new(0, 0, 0, 1.0)]);
    assert_eq!((run.pictures.clone(), run.changed.clone()), (vec![1, 0, 9, 9], vec![true, false]));
    run.decode(&l, &[Voxel::new(1, 0, 0, 2.0), Voxel::new(2, 0, 0, 3.0)]);
    assert_eq!((run.pictures.clone(), run.changed.clone()), (vec![1, 2, 3, 0], vec![true, true]));

    // the next burst: the caller clears the flags, so the first voxel clears again
    run.changed.iter_mut().for_each(|flag| *flag = false);
    run.decode(&l, &[Voxel::new(3, 0, 0, 8.0)]);
    assert_eq!((run.pictures.clone(), run.changed.clone()), (vec![1, 2, 0, 8], vec![false, true]));
    // channel 0 had no voxel in that burst and kept its picture; now it gets one and is cleared
    run.decode(&l, &[Voxel::new(0, 0, 0, 5.0)]);
    assert_eq!(run.pictures, [5, 0, 0, 8]);

    // flags that are never cleared by the caller keep a channel from being cleared again
    let mut run = Run::new(&l, 9);
    run.changed = vec![true, true];
    run.decode(&l, &[Voxel::new(0, 0, 0, 5.0)]);
    assert_eq!(run.pictures, [5, 9, 9, 9]);
}

#[test]
fn short_buffers_are_errors_and_longer_ones_are_fine() {
    let l = layout(2, 2, 2, Colours::Rgb);
    let mut pictures = vec![0; 24 + 5];
    let mut changed = vec![false; 2 + 3];
    assert_eq!(l.decode([].iter(), &mut pictures, &mut changed), Ok(()));
    assert_eq!(
        l.decode([].iter(), &mut pictures[..23], &mut changed),
        Err(CoderError::BufferTooSmall { needed: 24 })
    );
    assert_eq!(
        l.decode([].iter(), &mut pictures, &mut changed[..1]),
        Err(CoderError::BufferTooSmall { needed: 2 })
    );
}

#[test]
fn a_decoded_picture_encodes_back_to_the_voxels_it_came_from() {
    let l = layout(2, 4, 3, Colours::Rgb);
    let source: Vec<u8> = (0..36u32).map(|i| (i * 7 % 256) as u8).collect();
    let mut voxels = vec![];
    for channel in 0..2u16 {
        voxels.extend(
            encode(&l, channel, &source)
                .unwrap()
                .into_iter()
                .map(|(x, y, z, strength)| Voxel::new(x, y, z, strength)),
        );
    }
    let mut run = Run::new(&l, 0);
    run.decode(&l, &voxels);
    // bytes of 0 and 1 are not written, so they come back as 0
    for (picture, channel) in run.pictures.chunks(36).zip(0..) {
        for (index, byte) in picture.iter().enumerate() {
            assert_eq!(*byte, if source[index] > 1 { source[index] } else { 0 }, "channel {channel} byte {index}");
        }
    }
}

//endregion

//region Made From A Request

#[test]
fn a_request_gives_the_picture_layout_of_each_area() {
    for (unit, areas) in [
        (Unit::Sensor(SensorUnit::SimpleVision), 1),
        (Unit::Sensor(SensorUnit::SegmentedVision), 9),
        (Unit::Motor(MotorUnit::SimpleVisionOutput), 1),
    ] {
        for colours in [1u32, 2, 3] {
            let mut request = CorticalUnitSpawnRequest::new(unit).with_channels(channels(2));
            for area in 0..areas {
                request = request.with_channel_size(area, [5 + u32::from(area), 4, colours]).unwrap();
            }
            let UnitCoder::Areas(coders) = request.check().unwrap().coder().unwrap() else {
                panic!("areas")
            };
            assert_eq!(coders.len(), usize::from(areas));
            for area in 0..areas {
                let Some(AreaCoder::Picture(found)) = coders.get(area) else {
                    panic!("a picture area")
                };
                assert_eq!(found.channels(), channels(2));
                let shape = found.shape();
                assert_eq!(
                    (shape.width(), shape.height(), shape.colours().count()),
                    (5 + u32::from(area), 4, colours)
                );
            }
        }
    }
}

#[test]
fn the_default_pictures_are_the_sizes_of_the_table() {
    let defaults = |unit| {
        let UnitCoder::Areas(coders) = CorticalUnitSpawnRequest::new(unit).check().unwrap().coder().unwrap() else {
            panic!("areas")
        };
        coders
            .iter()
            .map(|c| match c {
                AreaCoder::Picture(l) => (l.shape().width(), l.shape().height(), l.shape().colours()),
                other => panic!("{other:?}"),
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(defaults(Unit::Sensor(SensorUnit::SimpleVision)), [(128, 128, Colours::Rgb)]);
    assert_eq!(defaults(Unit::Motor(MotorUnit::SimpleVisionOutput)), [(128, 128, Colours::Rgb)]);
    let nine = defaults(Unit::Sensor(SensorUnit::SegmentedVision));
    assert_eq!(nine.len(), 9);
    for (index, found) in nine.iter().enumerate() {
        assert_eq!(
            *found,
            if index == 4 { (128, 128, Colours::Rgb) } else { (32, 32, Colours::Grey) },
            "part {index}"
        );
    }
}

//endregion

/// Colour 3 and up is never read, so the alpha of a picture of four colours stays 0 while the others are read.
#[test]
fn the_alpha_of_four_colours_is_not_read() {
    let l = layout(1, 2, 1, Colours::Rgba);
    let mut run = Run::new(&l, 0);
    run.decode(
        &l,
        &[
            Voxel::new(0, 0, 0, 10.0),
            Voxel::new(0, 0, 2, 30.0),
            Voxel::new(0, 0, 3, 99.0),
            Voxel::new(1, 0, 3, 99.0),
        ],
    );
    assert_eq!(run.pictures, [10, 0, 30, 0, 0, 0, 0, 0]);
    // a channel that only got alpha voxels is neither cleared nor marked
    let mut run = Run::new(&l, 7);
    run.decode(&l, &[Voxel::new(0, 0, 3, 99.0)]);
    assert!(run.pictures.iter().all(|b| *b == 7) && run.changed == [false]);
    // the encoder still writes the alpha
    assert_eq!(encode(&l, 0, &[0, 0, 0, 200, 0, 0, 0, 0]).unwrap(), [(0, 0, 3, 200.0)]);
}
