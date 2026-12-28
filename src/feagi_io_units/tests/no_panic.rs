//! Nothing a robot or an old file can send may stop the program.

use crate::feagi_io_units::coders::picture::{Colours, PictureLayout, PictureShape};
use crate::feagi_io_units::{
    AllowedFrames, ColourSpace, Column, CorticalUnitSpawnRequest, Frames, GazeLayout, GazeState, GridLayout, JointScratch, MotorUnit,
    PercentageLayout, Placement, PoseLayout, Segmentation, SensorUnit, SinkFull, TextLayout, Unit, UnitArea, UnitCoder, ValueCount, Voxel,
};
use crate::feagi_io_units::{MidiControl, MidiLayout, PictureChanges, SpectrumColumn, SpectrumLayout, MAX_AREAS};
use std::fmt::Write;
use std::num::NonZeroU16;

/// A small generator with a fixed seed, so a failure can be repeated
struct XorShift(u64);

impl XorShift {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// Mostly zeros and ones, because the tags of the enums and options are made of them
    fn byte(&mut self) -> u8 {
        let n = self.next();
        let more = (n >> 8) as u8;
        match n % 10 {
            0..=4 => 0,
            5 | 6 => 1,
            7 => more % 14,
            8 => more % 5 + 2,
            _ => more,
        }
    }

    /// A number below `limit`, which must not be 0
    fn below(&mut self, limit: u64) -> u64 {
        self.next() % limit
    }

    /// A number from `low` to `high`, both included
    fn between(&mut self, low: u32, high: u32) -> u32 {
        low + (self.next() % (u64::from(high) - u64::from(low) + 1)) as u32
    }
}

/// The request the fields before the pose schema make
fn without_schema(bytes: &[u8]) -> Option<CorticalUnitSpawnRequest> {
    type Before = (Unit, u16, NonZeroU16, Frames, Placement, Option<bool>, [Option<[u32; 3]>; MAX_AREAS]);
    let (_, rest) = postcard::take_from_bytes::<Before>(bytes).ok()?;
    let mut wire = bytes[..bytes.len() - rest.len()].to_vec();
    wire.push(0);
    postcard::from_bytes(&wire).ok()
}

#[test]
fn random_bytes_decode_without_a_panic() {
    let mut random = XorShift(0x9E37_79B9_7F4A_7C15);
    let (mut requests, mut areas, mut listed) = (0usize, 0usize, 0usize);
    let mut text = String::new();
    for _ in 0..200_000 {
        let length = (random.next() % 40) as usize;
        let bytes: Vec<u8> = (0..length).map(|_| random.byte()).collect();
        // Any schema tag must not panic either
        if let Ok(request) = postcard::from_bytes::<CorticalUnitSpawnRequest>(&bytes) {
            let _ = request.check();
        }
        // Counted without a schema, so that random tags don't keep the strings away from the other checks
        if let Some(request) = without_schema(&bytes) {
            requests += 1;
            match request.check() {
                Ok(checked) => {
                    for row in [0u16, 1, 300, u16::MAX] {
                        for area in checked.areas(row) {
                            text.clear();
                            write!(text, "{} {:?}", area.name(), area.position()).expect("a string takes text");
                            listed += 1;
                        }
                    }
                }
                Err(error) => {
                    text.clear();
                    write!(text, "{error}").expect("a string takes text");
                }
            }
        }
        if let Ok(area) = postcard::from_bytes::<UnitArea>(&bytes) {
            areas += 1;
            assert!(usize::from(area.area()) < area.unit().definition().areas.len());
            let _ = (area.coding(), area.hold_last_frame(), area.occupies_same_place(&area));
        }
    }
    println!("decoded {requests} requests ({listed} areas listed) and {areas} unit areas from 200000 strings");
    assert!(requests > 100 && areas > 100 && listed >= 50, "the strings should reach the checks");
}

/// A random area size: within, at or next to a limit, or any number; `frames` gives about half the variant areas a variant width.
fn random_size(random: &mut XorShift, area: &crate::feagi_io_units::AreaDefinition, frames: Frames) -> [u32; 3] {
    let mut size = [0u32; 3];
    let kind = random.below(10);
    for (axis, slot) in size.iter_mut().enumerate() {
        let (smallest, largest) = (area.size_smallest[axis], area.size_largest[axis]);
        *slot = match kind {
            0..=3 => random.between(smallest, largest),
            4..=6 => [smallest, largest][random.below(2) as usize],
            7 | 8 => {
                let edge = [
                    smallest.wrapping_sub(1),
                    smallest.wrapping_add(1),
                    largest.wrapping_sub(1),
                    largest.wrapping_add(1),
                ];
                edge[random.below(4) as usize]
            }
            _ => random.next() as u32,
        };
    }
    if let Some(variant) = area
        .variants
        .iter()
        .filter(|variant| variant.frames == frames)
        .nth(random.below(3) as usize)
    {
        if random.below(2) == 0 {
            size[0] = variant.width;
        }
    }
    size
}

#[test]
fn requests_built_from_random_fields_list_areas_without_a_panic() {
    const TRIES: usize = 20_000;
    let mut random = XorShift(0x0DDB_1A5E_5BAD_5EED);
    let units: Vec<Unit> = SensorUnit::ALL
        .iter()
        .map(|unit| Unit::Sensor(*unit))
        .chain(MotorUnit::ALL.iter().map(|unit| Unit::Motor(*unit)))
        .collect();
    let (mut passed, mut listed) = (0usize, 0usize);
    let mut text = String::new();
    for _ in 0..TRIES {
        let unit = units[random.below(units.len() as u64) as usize];
        let definition = unit.definition();
        // Most requests ask for what the unit allows; the rest may ask for too much
        let frames = if matches!(definition.frames, AllowedFrames::AbsoluteOnly) && random.below(10) != 0 || random.below(2) == 0 {
            Frames::Absolute
        } else {
            Frames::Incremental
        };
        let placement = if random.below(2) == 0 {
            Placement::Linear
        } else {
            Placement::Fractional
        };
        let group = if random.below(4) == 0 {
            random.next() as u16
        } else {
            random.below(4) as u16
        };
        let channels = if random.below(10) == 0 {
            random.next() as u16
        } else {
            random.between(1, 8) as u16
        };
        let channels = NonZeroU16::new(channels).unwrap_or(NonZeroU16::MIN);
        let mut request = CorticalUnitSpawnRequest::new(unit)
            .with_group(group)
            .with_channels(channels)
            .with_frames(frames)
            .with_placement(placement);
        // A motor given a hold is refused, so only one in twenty of them gets one
        let hold = random.below(3);
        if hold != 0 && (matches!(unit, Unit::Sensor(_)) || random.below(20) == 0) {
            request = request.with_hold_last_frame(hold == 1);
        }
        let mut chosen: Vec<Option<[u32; 3]>> = Vec::new();
        for (index, area) in definition.areas.iter().enumerate() {
            if random.below(10) < 4 {
                chosen.push(None);
            } else {
                let size = random_size(&mut random, area, frames);
                request = request.with_channel_size(index as u8, size).expect("the unit has this area");
                chosen.push(Some(size));
            }
        }
        // And now and then a size for an area the unit does not have
        if random.below(50) == 0 {
            let missing = definition.areas.len() as u8 + random.below(3) as u8;
            assert!(request.with_channel_size(missing, [1, 1, 1]).is_err());
        }
        let Ok(checked) = request.check() else { continue };
        passed += 1;
        for row in [0u16, 1, u16::MAX] {
            let mut count = 0;
            for (index, area) in checked.areas(row).enumerate() {
                count += 1;
                listed += 1;
                text.clear();
                write!(text, "{} {:?}", area.name(), area.position()).expect("a string takes text");
                assert!(!text.is_empty());
                let definition_area = &definition.areas[index];
                let one_channel = match chosen[index] {
                    Some(size) => size,
                    None => match definition_area.variants.iter().find(|variant| variant.frames == frames) {
                        Some(variant) => [variant.width, definition_area.size_default[1], definition_area.size_default[2]],
                        None => definition_area.size_default,
                    },
                };
                let expected = [one_channel[0] * u32::from(channels.get()), one_channel[1], one_channel[2]];
                assert_eq!(area.size(), expected, "{unit:?} area {index}: one channel times the channels");
            }
            assert_eq!(count, definition.areas.len(), "{unit:?} lists every area");
        }
    }
    println!("{passed} of {TRIES} random requests passed check ({listed} areas listed)");
    assert!(passed * 4 >= TRIES, "at least a quarter should pass check: {passed} of {TRIES}");
}

//region Pictures, Shapes, Voxels And Gaze

fn random_voxel(random: &mut XorShift) -> Voxel {
    let place = |random: &mut XorShift| match random.below(6) {
        0 => u32::MAX - random.below(3) as u32,
        1 => 1 << 31,
        _ => random.below(9) as u32,
    };
    let strength = match random.below(8) {
        0 => f32::from_bits(random.next() as u32),
        1 => f32::NAN,
        2 => f32::INFINITY,
        3 => f32::NEG_INFINITY,
        _ => random.below(600) as f32 / 2.0,
    };
    Voxel::new(place(random), place(random), place(random), strength)
}

fn random_shape(random: &mut XorShift) -> Option<PictureShape> {
    let side = |random: &mut XorShift| match random.below(12) {
        0 => 0,
        1 => u32::MAX,
        2 => 70_000,
        _ => random.below(7) as u32 + 1,
    };
    let colours = Colours::from_count(random.below(5) as u32 + 1)?;
    PictureShape::new(side(random), side(random), colours).ok()
}

#[test]
fn random_pictures_shapes_and_voxels_never_panic_in_the_picture_coder() {
    let mut random = XorShift(0xA11C_E0FF_1CE5_0001);
    let (mut layouts, mut encoded, mut decoded) = (0usize, 0usize, 0usize);
    for _ in 0..30_000 {
        let channels = NonZeroU16::new(match random.below(10) {
            0 => u16::MAX,
            _ => random.below(5) as u16 + 1,
        })
        .unwrap();
        let Some(shape) = random_shape(&mut random) else { continue };
        let Ok(layout) = PictureLayout::new(channels, shape) else { continue };
        layouts += 1;
        let bytes = shape.bytes().expect("the layout checked it");
        // Only small pictures are filled; a huge one only gets the wrong length
        let length = if bytes < 500 && random.below(4) != 0 {
            bytes
        } else {
            random.below(40) as usize
        };
        let picture: Vec<u8> = (0..length).map(|_| random.byte()).collect();
        let room = random.below(30) as usize;
        let mut taken = 0;
        let channel = random.below(8) as u16;
        let result = layout.encode(channel, &picture, |_| {
            taken += 1;
            if taken > room {
                Err(SinkFull)
            } else {
                Ok(())
            }
        });
        encoded += usize::from(result.is_ok());
        let _ = result.map_err(|e| e.to_string());
        if bytes < 500 {
            // buffers that are right, short or long, voxels anywhere
            let total = layout.bytes_total().unwrap_or(0);
            let have = if total < 5_000 {
                total + random.below(3) as usize - random.below(2) as usize
            } else {
                0
            };
            let mut pictures = vec![0u8; have];
            let mut changed = vec![false; usize::from(channels.get().min(8)) + random.below(2) as usize];
            let voxels: Vec<Voxel> = (0..random.below(40)).map(|_| random_voxel(&mut random)).collect();
            let result = layout.decode(voxels.iter(), &mut pictures, &mut changed);
            decoded += usize::from(result.is_ok());
        }
    }
    println!("{layouts} layouts, {encoded} encodes and {decoded} decodes went through");
    assert!(layouts > 1000 && encoded > 500 && decoded > 100);
}

#[test]
fn random_limits_rows_and_buffers_never_panic_in_the_changed_pixels() {
    let mut random = XorShift(0xC4A6_ED00_0000_0007);
    let (mut made, mut counted, mut encoded) = (0usize, 0usize, 0usize);
    for _ in 0..30_000 {
        let Some(shape) = random_shape(&mut random) else { continue };
        let bytes = shape.bytes().expect("the shape checked it");
        let share = |random: &mut XorShift| match random.below(8) {
            0 => f32::from_bits(random.next() as u32),
            _ => random.below(9) as f32 / 8.0,
        };
        let change = random.next() as u8..=random.next() as u8;
        let Ok(step) = PictureChanges::new(shape, change, share(&mut random)..=share(&mut random)) else {
            continue;
        };
        made += 1;
        let _ = step.share_of(random.next() as u32);
        let buffer = |random: &mut XorShift| {
            let length = if bytes < 500 && random.below(4) != 0 {
                bytes
            } else {
                random.below(40) as usize
            };
            (0..length).map(|_| random.byte()).collect::<Vec<u8>>()
        };
        let (last, picture) = (buffer(&mut random), buffer(&mut random));
        let last = (random.below(3) != 0).then_some(last.as_slice());
        let row = |random: &mut XorShift| match random.below(6) {
            0 => u32::MAX - random.below(3) as u32,
            1 => shape.height(),
            _ => random.below(9) as u32,
        };
        let rows = row(&mut random)..row(&mut random);
        counted += usize::from(step.count(last, &picture, rows.clone()).is_ok());
        let Ok(layout) = PictureLayout::new(NonZeroU16::MIN, shape) else {
            continue;
        };
        let channel = random.below(2) as u16;
        encoded += usize::from(step.encode(&layout, channel, last, &picture, rows, |_| Ok(())).is_ok());
    }
    println!("{made} limits made, {counted} counts and {encoded} encodes went through");
    assert!(made > 500 && counted > 50 && encoded > 20);
}

#[test]
fn random_cameras_gazes_and_buffers_never_panic_in_the_segmentation() {
    let mut random = XorShift(0x5E6_4E47_0000_0002);
    let (mut made, mut cut, mut written, mut moved) = (0usize, 0usize, 0usize, 0usize);
    let colours_of = |random: &mut XorShift| (random.below(3) + 1) as u32;
    for _ in 0..4_000 {
        let n = NonZeroU16::new(random.below(3) as u16 + 1).unwrap();
        let mut request = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::SegmentedVision)).with_channels(n);
        for part in 0..9u8 {
            request = request
                .with_channel_size(part, [random.below(9) as u32 + 1, random.below(9) as u32 + 1, colours_of(&mut random)])
                .expect("the unit has nine areas");
        }
        let UnitCoder::Areas(coders) = request.check().expect("passes").coder().expect("coder") else {
            panic!("areas")
        };
        // Mostly cameras a segmentation can take, now and then any shape
        let camera = if random.below(5) == 0 {
            let Some(shape) = random_shape(&mut random) else { continue };
            shape
        } else {
            let colours = Colours::from_count(random.below(2) as u32 + 3).expect("colours");
            PictureShape::new(random.below(60) as u32 + 1, random.below(60) as u32 + 1, colours).expect("shape")
        };
        let gaze = |random: &mut XorShift| match random.below(10) {
            0 => f32::from_bits(random.next() as u32),
            1 => [0.0, 1.0, -0.0, 0.5][random.below(4) as usize],
            _ => random.below(17) as f32 / 16.0,
        };
        let start = GazeState::from_numbers(gaze(&mut random), gaze(&mut random), gaze(&mut random));
        let space = if random.below(2) == 0 { ColourSpace::Linear } else { ColourSpace::Gamma };
        let Ok(mut segmentation) = Segmentation::new(camera, &coders, start, space) else {
            continue;
        };
        made += 1;
        let bytes = camera.bytes().expect("the layout checked it");
        for _ in 0..4 {
            let length = if bytes < 3_000 && random.below(5) != 0 {
                bytes
            } else {
                random.below(20) as usize
            };
            let picture: Vec<u8> = (0..length).map(|_| random.byte()).collect();
            let part = random.below(11) as u8;
            let mut out = vec![0u8; random.below(400) as usize];
            cut += usize::from(segmentation.cut(&picture, part, &mut out).is_ok());
            let channel = random.below(4) as u16;
            written += usize::from(segmentation.encode(channel, &picture, part, |_| Ok(())).is_ok());
            let next = GazeState::from_numbers(gaze(&mut random), gaze(&mut random), gaze(&mut random));
            moved += usize::from(segmentation.set_gaze(next).is_ok());
        }
    }
    println!("{made} segmentations made, {cut} cuts, {written} encodes and {moved} gazes set went through");
    assert!(made > 200 && cut > 100 && written > 100 && moved > 100);
}

/// Any voxels into the gaze and percentage decoders, with buffers just long enough.
#[test]
fn random_voxels_never_panic_in_the_other_decoders() {
    let mut random = XorShift(0xDEC0_DE00_0000_0003);
    let mut ran = 0usize;
    for _ in 0..20_000 {
        let n = random.below(3) as usize + 1;
        let channels = NonZeroU16::new(n as u16).unwrap();
        let voxels: Vec<Voxel> = (0..random.below(30)).map(|_| random_voxel(&mut random)).collect();
        let placement = if random.below(2) == 0 {
            Placement::Linear
        } else {
            Placement::Fractional
        };
        let depth = random.below(40) as u32 + 1;
        let values = [ValueCount::One, ValueCount::Two, ValueCount::Three, ValueCount::Four][random.below(4) as usize];
        let layout = PercentageLayout::new(channels, values, random.below(2) == 0, placement, depth).expect("layout");
        let mut columns = vec![Column::default(); layout.scratch_columns()];
        let mut state = vec![0.0; layout.values_total() as usize];
        let mut changed = vec![false; n];
        ran += usize::from(layout.decode(voxels.iter(), &mut columns, &mut state, &mut changed).is_ok());
        let width = random.below(6) as u32 + 1;
        let gaze = GazeLayout::new(
            channels,
            placement,
            [width, random.below(4) as u32 + 1, if random.below(2) == 0 { 1 } else { depth }],
            depth,
        )
        .expect("layout");
        let (mut scratch, mut states, mut flags) = (vec![Column::default(); gaze.scratch_columns()], vec![GazeState::new(); n], vec![false; n]);
        ran += usize::from(
            gaze.decode(voxels.iter(), voxels.iter().rev(), &mut scratch, &mut states, &mut flags)
                .is_ok(),
        );
    }
    assert_eq!(ran, 40_000);
}

//endregion

//region Grids, Text And Poses

/// A side of a layout: 0, a small number, a number that makes the area too large, or the largest.
fn random_side(random: &mut XorShift) -> u32 {
    match random.below(12) {
        0 => 0,
        1 => u32::MAX,
        2 => 70_000,
        3 => 2000,
        _ => random.below(7) as u32 + 1,
    }
}

fn random_channels(random: &mut XorShift) -> NonZeroU16 {
    NonZeroU16::new(match random.below(10) {
        0 => u16::MAX,
        _ => random.below(5) as u16 + 1,
    })
    .unwrap()
}

#[test]
fn random_grids_tokens_poses_and_voxels_never_panic() {
    let mut random = XorShift(0x6121_D7E8_0000_0004);
    let (mut grids, mut texts, mut poses, mut ran) = (0usize, 0usize, 0usize, 0usize);
    for _ in 0..30_000 {
        let channels = random_channels(&mut random);
        let voxels: Vec<Voxel> = (0..random.below(30)).map(|_| random_voxel(&mut random)).collect();
        let room = random.below(30) as usize;
        let channel = random.below(8) as u16;
        let sink = |taken: &mut usize| {
            *taken += 1;
            if *taken > room {
                Err(SinkFull)
            } else {
                Ok(())
            }
        };
        let (width, height, depth) = (random_side(&mut random), random_side(&mut random), random_side(&mut random));

        if let Ok(layout) = GridLayout::new(channels, width, height, depth) {
            grids += 1;
            let small = layout.values_total() < 3000;
            // buffers that are right, short or long, a grid of the right or another length
            let length = if layout.values() < 500 && random.below(4) != 0 {
                layout.values()
            } else {
                random.below(40) as usize
            };
            let values: Vec<f32> = (0..length).map(|_| f32::from_bits(random.next() as u32)).collect();
            let mut taken = 0;
            ran += usize::from(layout.encode(channel, &values, |_| sink(&mut taken)).is_ok());
            if small {
                let have = layout.values_total() + random.below(3) as usize - random.below(2) as usize;
                let mut changed = vec![false; usize::from(channels.get().min(8)) + random.below(2) as usize];
                ran += usize::from(layout.decode(voxels.iter(), &mut vec![0.0; have], &mut changed).is_ok());
            }
        }

        let token_depth = match random.below(8) {
            0 => 0,
            1 => 33,
            2 => u32::MAX,
            _ => random.below(32) as u32 + 1,
        };
        if let Ok(layout) = TextLayout::new(channels, token_depth) {
            texts += 1;
            let token = match random.below(4) {
                0 => u32::MAX,
                1 => u32::MAX - 1,
                _ => random.next() as u32 >> random.below(32),
            };
            let mut taken = 0;
            ran += usize::from(layout.encode(channel, token, |_| sink(&mut taken)).is_ok());
            let n = usize::from(channels.get().min(8));
            let mut changed = vec![false; n + random.below(2) as usize];
            ran += usize::from(
                layout
                    .decode(voxels.iter(), &mut vec![None; n + random.below(2) as usize], &mut changed)
                    .is_ok(),
            );
        }

        if let Ok(layout) = PoseLayout::new(channels, width, height, depth) {
            poses += 1;
            if layout.joints_total() < 3000 {
                let scratch = layout.scratch_joints() + random.below(2) as usize;
                let joints = layout.joints_total() + random.below(2) as usize;
                let mut changed = vec![false; usize::from(channels.get()) - random.below(2) as usize];
                ran += usize::from(
                    layout
                        .decode(
                            voxels.iter(),
                            &mut vec![JointScratch::default(); scratch],
                            &mut vec![None; joints],
                            &mut changed,
                        )
                        .is_ok(),
                );
            }
        }
    }
    println!("{grids} grid, {texts} text and {poses} pose layouts, {ran} calls went through");
    assert!(grids > 500 && texts > 500 && poses > 500 && ran > 500);
}

//endregion

//region Sound

#[test]
fn random_spectra_notes_levels_and_voxels_never_panic() {
    let mut random = XorShift(0x50C4_D7E8_0000_0005);
    let (mut spectra, mut instruments, mut ran) = (0usize, 0usize, 0usize);
    for _ in 0..30_000 {
        let channels = random_channels(&mut random);
        let voxels: Vec<Voxel> = (0..random.below(30)).map(|_| random_voxel(&mut random)).collect();
        let room = random.below(30) as usize;
        let channel = random.below(8) as u16;
        let sink = |taken: &mut usize| {
            *taken += 1;
            if *taken > room {
                Err(SinkFull)
            } else {
                Ok(())
            }
        };
        let (columns, steps) = (random_side(&mut random), random_side(&mut random));
        if let Ok(layout) = SpectrumLayout::new(channels, columns, steps) {
            spectra += 1;
            let length = if layout.columns() < 500 && random.below(4) != 0 {
                layout.columns() as usize
            } else {
                random.below(40) as usize
            };
            let spectrum: Vec<SpectrumColumn> = (0..length)
                .map(|_| SpectrumColumn {
                    magnitude: f32::from_bits(random.next() as u32),
                    phase_step: random.below(10) as u32 + if random.below(8) == 0 { u32::MAX - 9 } else { 0 },
                })
                .collect();
            let mut taken = 0;
            ran += usize::from(layout.encode(channel, &spectrum, |_| sink(&mut taken)).is_ok());
            if layout.columns_total() < 3000 {
                let have = layout.columns_total() + random.below(3) as usize - random.below(2) as usize;
                let mut changed = vec![false; usize::from(channels.get().min(8)) + random.below(2) as usize];
                ran += usize::from(
                    layout
                        .decode(voxels.iter(), &mut vec![SpectrumColumn::default(); have], &mut changed)
                        .is_ok(),
                );
            }
        }

        let placement = if random.below(2) == 0 {
            Placement::Linear
        } else {
            Placement::Fractional
        };
        let depth = match random.below(8) {
            0 => 0,
            1 => u32::MAX,
            2 => 1025,
            _ => random.below(40) as u32 + 1,
        };
        if let Ok(layout) = MidiLayout::new(channels, columns, placement, depth) {
            instruments += 1;
            let length = if layout.notes() < 500 && random.below(4) != 0 {
                layout.notes() as usize
            } else {
                random.below(40) as usize
            };
            let strengths: Vec<f32> = (0..length).map(|_| f32::from_bits(random.next() as u32)).collect();
            let mut taken = 0;
            ran += usize::from(layout.encode_notes(channel, &strengths, |_| sink(&mut taken)).is_ok());
            let mut levels = [None; MidiControl::COUNT];
            for level in &mut levels {
                *level = (random.below(3) != 0).then(|| f32::from_bits(random.next() as u32));
            }
            let mut taken = 0;
            ran += usize::from(layout.encode_controls(channel, &levels, |_| sink(&mut taken)).is_ok());
            if layout.notes_total() < 3000 {
                let short = |random: &mut XorShift| usize::from(random.below(5) == 0);
                let mut changed = vec![false; usize::from(channels.get().min(8)) - short(&mut random).min(1)];
                ran += usize::from(
                    layout
                        .decode(
                            voxels.iter(),
                            voxels.iter().rev(),
                            &mut vec![0.0; layout.notes_total() - short(&mut random).min(layout.notes_total())],
                            &mut vec![None; layout.controls_total() - short(&mut random)],
                            &mut vec![Column::default(); layout.scratch_columns() - short(&mut random)],
                            &mut changed,
                        )
                        .is_ok(),
                );
            }
        }
    }
    println!("{spectra} spectrum and {instruments} MIDI layouts, {ran} calls went through");
    assert!(spectra > 500 && instruments > 100 && ran > 500);
}

//endregion
