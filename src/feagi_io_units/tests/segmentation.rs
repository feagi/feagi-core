//! Cutting one camera picture into nine by the gaze, with numbers worked out by hand.

use core::num::NonZeroU16;

use crate::feagi_io_units::coders::picture::{Colours, PictureLayout, PictureShape};
use crate::feagi_io_units::{
    AreaCoder, AreaCoders, CoderError, ColourSpace, CorticalUnitSpawnRequest, GazeState, Segmentation, SensorUnit, Unit, UnitCoder, Voxel,
};

fn channels(n: u16) -> NonZeroU16 {
    NonZeroU16::new(n).expect("not 0")
}

fn shape(width: u32, height: u32, colours: Colours) -> PictureShape {
    PictureShape::new(width, height, colours).expect("shape")
}

/// The nine areas of a Segmented Vision unit: `centre` and `around` are width, height and colours.
fn nine(n: u16, centre: [u32; 3], around: [u32; 3]) -> AreaCoders {
    let mut request = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::SegmentedVision)).with_channels(channels(n));
    for part in 0..9u8 {
        request = request.with_channel_size(part, if part == 4 { centre } else { around }).expect("area");
    }
    let UnitCoder::Areas(coders) = request.check().expect("passes").coder().expect("coder") else {
        panic!("areas")
    };
    coders
}

fn gaze(x: f32, y: f32, size: f32) -> GazeState {
    GazeState::from_numbers(x, y, size)
}

/// A camera whose bytes say where they are: red is the row, green the column and blue 100.
fn camera_bytes(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = vec![];
    for row in 0..height {
        for column in 0..width {
            bytes.extend([row as u8, column as u8, 100]);
        }
    }
    bytes
}

fn cut(s: &Segmentation, camera: &[u8], part: u8) -> Vec<u8> {
    let mut out = vec![0; s.shape_of(part).unwrap().bytes().unwrap()];
    s.cut(camera, part, &mut out).expect("cuts");
    out
}

//region Cuts

/// A 12 x 12 camera, the gaze in the middle at half size and a square centre: the centre is pixels
/// 3 to 9 (not included) across and down, and the eight parts are what is left.
#[test]
fn the_middle_gaze_cuts_the_picture_in_nine() {
    let coders = nine(1, [6, 6, 3], [3, 3, 3]);
    let s = Segmentation::new(shape(12, 12, Colours::Rgb), &coders, gaze(0.5, 0.5, 0.5), ColourSpace::Linear).expect("segments");
    let camera = camera_bytes(12, 12);
    // The columns are cut at 0, 3, 9, 12 and the rows at 0, 3, 9, 12, so the cuts are 3, 6 and 3 wide.
    // Part 0 is lower left, part 8 upper right: rows from the bottom, columns from the left.
    let columns = [(0, 3), (3, 6), (9, 3)];
    let rows = [(9, 3), (3, 6), (0, 3)];
    for part in 0..9usize {
        let ((column, cut_width), (row, cut_height)) = (columns[part % 3], rows[part / 3]);
        let out_size = if part == 4 { 6 } else { 3 };
        let picture = cut(&s, &camera, part as u8);
        assert_eq!(picture.len(), out_size * out_size * 3, "part {part}");
        // The source pixel is the whole part of the index times the scale: 2 for a cut of 6 shown in 3
        let (scale_across, scale_down) = (cut_width / out_size, cut_height / out_size);
        for (index, pixel) in picture.chunks(3).enumerate() {
            let (r, c) = (index / out_size, index % out_size);
            assert_eq!(
                pixel,
                [(row + r * scale_down) as u8, (column + c * scale_across) as u8, 100],
                "part {part} pixel {index}"
            );
        }
    }
}

#[test]
fn a_part_is_taken_by_the_whole_part_of_index_times_scale() {
    // The centre cut is 6 x 6 and its area 2 x 2: scale 3, so the pixels 0 and 3 of the cut
    let coders = nine(1, [2, 2, 3], [3, 3, 3]);
    let s = Segmentation::new(shape(12, 12, Colours::Rgb), &coders, gaze(0.5, 0.5, 0.5), ColourSpace::Linear).expect("segments");
    let centre = cut(&s, &camera_bytes(12, 12), 4);
    assert_eq!(centre, [3, 3, 100, 3, 6, 100, 6, 3, 100, 6, 6, 100]);
    // A part larger than its cut repeats pixels and never reads past the cut: 3 -> 10 has scale 0.3
    let coders = nine(1, [2, 2, 3], [10, 10, 3]);
    let s = Segmentation::new(shape(12, 12, Colours::Rgb), &coders, gaze(0.5, 0.5, 0.5), ColourSpace::Linear).expect("segments");
    let lower_left = cut(&s, &camera_bytes(12, 12), 0);
    let last = &lower_left[(9 * 10 + 9) * 3..];
    // index 9 * 0.3 = 2.7 -> pixel 2 of the cut: row 9 + 2, column 2
    assert_eq!(last, [11, 2, 100]);
}

#[test]
fn the_gaze_moves_and_resizes_the_centre() {
    let coders = nine(1, [4, 4, 3], [2, 2, 3]);
    let camera = camera_bytes(20, 20);
    // size 0.5 on 20 pixels: the centre is 10 wide. At the left edge it starts at pixel 1 (never 0).
    // Hand-worked: x = 0 * (0.75 - 0.25) + 0.25 = 0.25, left = 0.25 - 0.25 = 0, so max(1, 0) = 1; right = 0.5 -> 10
    let s = Segmentation::new(shape(20, 20, Colours::Rgb), &coders, gaze(0.0, 0.5, 0.5), ColourSpace::Linear).expect("segments");
    // the centre area is 4 x 4: scale (10 - 1) / 4 = 2.25; its first pixel is column 1, and its last column 1 + floor(3 * 2.25) = 7
    let centre = cut(&s, &camera, 4);
    assert_eq!(&centre[..3], [5, 1, 100]); // top = 0.5 - 0.25 = 0.25 -> row 5
    assert_eq!(&centre[9..12], [5, 7, 100]);
    // moving the gaze to the right edge moves the centre to the right
    let mut s = s;
    s.set_gaze(gaze(1.0, 0.5, 0.5)).expect("moves");
    let centre = cut(&s, &camera, 4);
    // x = 0.75, left = 0.5 -> 10, right = 1.0 -> min(19, 20) = 19; width 9, scale 2.25
    assert_eq!(&centre[..3], [5, 10, 100]);
    assert_eq!(&centre[9..12], [5, 16, 100]);
}

#[test]
fn the_shape_of_the_centre_sets_the_aspect() {
    let camera = camera_bytes(20, 20);
    // A wide centre area, 8 x 4: the width is the size and the height half of it. At size 1.0 the
    // wide one is the whole width and the middle half of the height: pixels 1 to 19 and 5 to 15
    let wide = Segmentation::new(
        shape(20, 20, Colours::Rgb),
        &nine(1, [8, 4, 3], [2, 2, 3]),
        gaze(0.5, 0.5, 1.0),
        ColourSpace::Linear,
    )
    .expect("wide");
    let centre = cut(&wide, &camera, 4);
    assert_eq!(&centre[..3], [1, 5, 100]);
    // A high one, 4 x 8: the height is the size
    let high = Segmentation::new(
        shape(20, 20, Colours::Rgb),
        &nine(1, [4, 8, 3], [2, 2, 3]),
        gaze(0.5, 0.5, 1.0),
        ColourSpace::Linear,
    )
    .expect("high");
    let centre = cut(&high, &camera, 4);
    assert_eq!(&centre[..3], [5, 1, 100]);
    // A square one is a square: the fraction is the same across and down
    let square = Segmentation::new(
        shape(20, 20, Colours::Rgb),
        &nine(1, [4, 4, 3], [2, 2, 3]),
        gaze(0.5, 0.5, 1.0),
        ColourSpace::Linear,
    )
    .expect("square");
    let centre = cut(&square, &camera, 4);
    assert_eq!(&centre[..3], [1, 1, 100]);
}

//endregion

//region Colours

/// Pure red, green and blue camera pixels as grey, with both sets of weights, rounded half up
#[test]
fn grey_is_the_weighted_sum_rounded() {
    let coders = nine(1, [1, 1, 1], [1, 1, 1]);
    let one = |space: ColourSpace, pixel: [u8; 3]| {
        let mut camera = vec![];
        for _ in 0..9 {
            camera.extend(pixel);
        }
        let s = Segmentation::new(shape(3, 3, Colours::Rgb), &coders, gaze(0.5, 0.5, 0.5), space).expect("segments");
        cut(&s, &camera, 0)
    };
    assert_eq!(one(ColourSpace::Linear, [255, 0, 0]), [54]); // 0.2126 * 255 = 54.2
    assert_eq!(one(ColourSpace::Linear, [0, 255, 0]), [182]); // 182.4
    assert_eq!(one(ColourSpace::Linear, [0, 0, 255]), [18]); // 18.4
    assert_eq!(one(ColourSpace::Linear, [255, 255, 255]), [255]);
    assert_eq!(one(ColourSpace::Gamma, [255, 0, 0]), [76]); // 76.2
    assert_eq!(one(ColourSpace::Gamma, [0, 255, 0]), [150]); // 149.7
    assert_eq!(one(ColourSpace::Gamma, [0, 0, 255]), [29]); // 29.07
    assert_eq!(one(ColourSpace::Gamma, [255, 255, 255]), [255]);
    assert_eq!(one(ColourSpace::Gamma, [0, 0, 0]), [0]);
}

#[test]
fn a_fourth_colour_is_not_read_for_grey_or_for_three_colours() {
    let coders = nine(1, [1, 1, 3], [1, 1, 1]);
    let camera: Vec<u8> = (0..9).flat_map(|_| [255, 0, 0, 77]).collect();
    let s = Segmentation::new(shape(3, 3, Colours::Rgba), &coders, gaze(0.5, 0.5, 0.5), ColourSpace::Gamma).expect("segments");
    assert_eq!(cut(&s, &camera, 0), [76]);
    assert_eq!(cut(&s, &camera, 4), [255, 0, 0]);
}

#[test]
fn fewer_colours_out_take_the_first_ones() {
    let coders = nine(1, [1, 1, 2], [1, 1, 3]);
    let camera: Vec<u8> = (0..9).flat_map(|_| [10, 20, 30, 40]).collect();
    let s = Segmentation::new(shape(3, 3, Colours::Rgba), &coders, gaze(0.5, 0.5, 0.5), ColourSpace::Linear).expect("segments");
    assert_eq!(cut(&s, &camera, 4), [10, 20]);
    assert_eq!(cut(&s, &camera, 0), [10, 20, 30]);
}

/// The old core stops the program here (it reads colours 1 and 2 of a one-colour pixel); here the value is copied.
#[test]
fn a_greyscale_camera_to_a_greyscale_part_copies_the_value() {
    let coders = nine(1, [6, 6, 1], [3, 3, 1]);
    let camera: Vec<u8> = (0..144u32).map(|i| i as u8).collect();
    let s = Segmentation::new(shape(12, 12, Colours::Grey), &coders, gaze(0.5, 0.5, 0.5), ColourSpace::Gamma).expect("segments");
    let lower_left = cut(&s, &camera, 0);
    // the cut starts at row 9 and column 0 and is as big as the part
    assert_eq!(lower_left, [108, 109, 110, 120, 121, 122, 132, 133, 134]);
    // the colour space does not matter for a copy
    let other = Segmentation::new(shape(12, 12, Colours::Grey), &coders, gaze(0.5, 0.5, 0.5), ColourSpace::Linear).expect("segments");
    assert_eq!(cut(&other, &camera, 0), lower_left);
}

//endregion

//region Refusals

#[test]
fn what_cannot_be_cut_is_refused() {
    let coders = nine(1, [2, 2, 3], [2, 2, 3]);
    let make = |camera: PictureShape, gaze: GazeState| Segmentation::new(camera, &coders, gaze, ColourSpace::Linear).map(|_| ());
    let middle = gaze(0.5, 0.5, 0.5);
    assert_eq!(make(shape(3, 3, Colours::Rgb), middle), Ok(()));
    assert_eq!(make(shape(2, 9, Colours::Rgb), middle), Err(CoderError::CameraTooSmall));
    assert_eq!(make(shape(9, 2, Colours::Rgb), middle), Err(CoderError::CameraTooSmall));
    assert_eq!(make(shape(9, 9, Colours::RedGreen), middle), Err(CoderError::CameraColours));
    // a part with more colours than the camera
    assert_eq!(make(shape(9, 9, Colours::Grey), middle), Err(CoderError::MoreColoursOut { part: 0 }));
    let grey_around = nine(1, [2, 2, 3], [2, 2, 1]);
    assert_eq!(
        Segmentation::new(shape(9, 9, Colours::Grey), &grey_around, middle, ColourSpace::Linear).map(|_| ()),
        Err(CoderError::MoreColoursOut { part: 4 })
    );
    // a gaze outside 0 to 1, or not a number
    for bad in [-0.0001, 1.0001, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        for (x, y, size) in [(bad, 0.5, 0.5), (0.5, bad, 0.5), (0.5, 0.5, bad)] {
            assert_eq!(
                make(shape(9, 9, Colours::Rgb), gaze(x, y, size)),
                Err(CoderError::GazeOutOfRange),
                "{x} {y} {size}"
            );
        }
    }
    // the ends are fine
    for (x, y, size) in [(0.0, 0.0, 1.0), (1.0, 1.0, 1.0), (1.0, 0.0, 0.5)] {
        assert_eq!(make(shape(9, 9, Colours::Rgb), gaze(x, y, size)), Ok(()), "{x} {y} {size}");
    }
    // a centre without a pixel
    assert_eq!(make(shape(9, 9, Colours::Rgb), gaze(0.5, 0.5, 0.0)), Err(CoderError::NoCentrePixel));
}

#[test]
fn a_set_gaze_that_is_refused_leaves_the_old_one() {
    let coders = nine(1, [2, 2, 3], [2, 2, 3]);
    let camera = camera_bytes(12, 12);
    let mut s = Segmentation::new(shape(12, 12, Colours::Rgb), &coders, gaze(0.5, 0.5, 0.5), ColourSpace::Linear).expect("segments");
    let before: Vec<Vec<u8>> = (0..9).map(|part| cut(&s, &camera, part)).collect();
    for bad in [gaze(f32::NAN, 0.5, 0.5), gaze(0.5, 0.5, 0.0), gaze(2.0, 0.5, 0.5)] {
        assert!(s.set_gaze(bad).is_err());
        let after: Vec<Vec<u8>> = (0..9).map(|part| cut(&s, &camera, part)).collect();
        assert_eq!(before, after);
    }
    s.set_gaze(gaze(0.0, 1.0, 0.5)).expect("moves");
    assert_ne!(cut(&s, &camera, 4), before[4]);
}

#[test]
fn the_nine_areas_must_be_pictures_of_one_channel_count() {
    // Areas that are not pictures
    let UnitCoder::Areas(not_pictures) = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Infrared))
        .check()
        .unwrap()
        .coder()
        .unwrap()
    else {
        panic!("areas")
    };
    let camera = shape(9, 9, Colours::Rgb);
    let result = Segmentation::new(camera, &not_pictures, gaze(0.5, 0.5, 0.5), ColourSpace::Linear);
    assert_eq!(result.map(|_| ()), Err(CoderError::BadLayout));
    // One picture is not nine
    let UnitCoder::Areas(one) = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::SimpleVision))
        .check()
        .unwrap()
        .coder()
        .unwrap()
    else {
        panic!("areas")
    };
    assert!(matches!(one.get(0), Some(AreaCoder::Picture(_))));
    let result = Segmentation::new(camera, &one, gaze(0.5, 0.5, 0.5), ColourSpace::Linear);
    assert_eq!(result.map(|_| ()), Err(CoderError::BadLayout));
}

#[test]
fn a_wrong_camera_part_or_buffer_is_an_error() {
    let coders = nine(2, [2, 2, 3], [3, 3, 3]);
    let s = Segmentation::new(shape(12, 12, Colours::Rgb), &coders, gaze(0.5, 0.5, 0.5), ColourSpace::Linear).expect("segments");
    let camera = camera_bytes(12, 12);
    let mut out = vec![0; 27];
    assert_eq!(
        s.cut(&camera[1..], 0, &mut out),
        Err(CoderError::WrongPictureLength { expected: 432, got: 431 })
    );
    assert_eq!(s.cut(&camera, 9, &mut out), Err(CoderError::NoSuchPart { part: 9 }));
    assert_eq!(s.cut(&camera, 0, &mut out[..26]), Err(CoderError::BufferTooSmall { needed: 27 }));
    assert_eq!(s.cut(&camera, 0, &mut out), Ok(()));
    let sink = |_: Voxel| Ok(());
    assert_eq!(s.encode(2, &camera, 0, sink), Err(CoderError::UnknownChannel { channel: 2 }));
    assert_eq!(s.encode(0, &camera, 9, sink), Err(CoderError::NoSuchPart { part: 9 }));
    assert_eq!(
        s.encode(0, &camera[..5], 0, sink),
        Err(CoderError::WrongPictureLength { expected: 432, got: 5 })
    );
}

//endregion

//region Encode

/// `encode` gives exactly the voxels of `cut` followed by `PictureLayout::encode`.
#[test]
fn encode_is_a_cut_followed_by_a_picture_encode() {
    let coders = nine(3, [4, 4, 3], [3, 2, 1]);
    for (width, height) in [(12, 12), (13, 9), (30, 31)] {
        let camera = camera_bytes(width, height);
        for gaze in [gaze(0.5, 0.5, 0.5), gaze(0.0, 0.0, 1.0), gaze(1.0, 0.3, 0.2)] {
            let s = Segmentation::new(shape(width, height, Colours::Rgb), &coders, gaze, ColourSpace::Gamma).expect("segments");
            for part in 0..9u8 {
                let Some(AreaCoder::Picture(layout)) = coders.get(part) else {
                    panic!("a picture")
                };
                let picture = cut(&s, &camera, part);
                for channel in 0..3 {
                    let (mut direct, mut through) = (vec![], vec![]);
                    s.encode(channel, &camera, part, |v| {
                        direct.push(v);
                        Ok(())
                    })
                    .expect("encodes");
                    layout
                        .encode(channel, &picture, |v| {
                            through.push(v);
                            Ok(())
                        })
                        .expect("encodes");
                    assert_eq!(direct, through, "{width}x{height} part {part} channel {channel}");
                }
            }
        }
    }
}

#[test]
fn the_layouts_of_the_parts_are_pictures_of_the_request() {
    let coders = nine(2, [6, 6, 3], [3, 3, 1]);
    let s = Segmentation::new(shape(12, 12, Colours::Rgb), &coders, gaze(0.5, 0.5, 0.5), ColourSpace::Linear).expect("segments");
    assert_eq!(s.channels(), channels(2));
    assert_eq!(s.shape_of(4), Some(shape(6, 6, Colours::Rgb)));
    assert_eq!(s.shape_of(0), Some(shape(3, 3, Colours::Grey)));
    assert_eq!(s.shape_of(9), None);
    let layout: PictureLayout = match coders.get(4) {
        Some(AreaCoder::Picture(layout)) => *layout,
        _ => panic!("a picture"),
    };
    assert_eq!(layout.shape(), shape(6, 6, Colours::Rgb));
}

//endregion
