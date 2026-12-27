//! The coder of a whole unit, made from a checked request, for every unit of the table.

use core::num::NonZeroU16;

use crate::feagi_io_units::coders::percentage::Column;
use crate::feagi_io_units::coders::pointer::{PointerForm, PointerKind};
use crate::feagi_io_units::{
    AreaCoder, AreaDefinition, CoderError, CoderRule, CorticalUnitSpawnRequest, Frames, GazeLayout, GazeState, GridLayout, MidiControl, MidiLayout,
    MotorUnit, PercentageLayout, Placement, PointerLayout, PoseLayout, RequestError, SensorUnit, ServoLayout, SlidersLayout, Unit, UnitCoder,
    ValueCount, Voxel, MAX_DEPTH,
};

fn channels(n: u16) -> NonZeroU16 {
    NonZeroU16::new(n).expect("not 0")
}

fn every_unit() -> Vec<Unit> {
    SensorUnit::ALL
        .iter()
        .map(|u| Unit::Sensor(*u))
        .chain(MotorUnit::ALL.iter().map(|u| Unit::Motor(*u)))
        .collect()
}

/// Another size for one channel of an area: the narrowest width the frames allow, and a depth
/// that is not the default.
fn other_size(area: &AreaDefinition, frames: Frames) -> [u32; 3] {
    let x = area
        .variants
        .iter()
        .find(|variant| variant.frames == frames)
        .map_or(area.size_smallest[0], |variant| variant.width);
    [x, area.size_smallest[1], area.size_largest[2].min(77).max(area.size_smallest[2])]
}

fn request(unit: Unit, frames: Frames, placement: Placement, n: u16, other: bool) -> CorticalUnitSpawnRequest {
    let mut request = CorticalUnitSpawnRequest::new(unit)
        .with_frames(frames)
        .with_placement(placement)
        .with_channels(channels(n));
    if other {
        for (index, area) in unit.definition().areas.iter().enumerate() {
            request = request
                .with_channel_size(index as u8, other_size(area, frames))
                .expect("the unit has this area");
        }
    }
    request
}

/// The kind of coder a rule gives.
fn kind_fits(rule: CoderRule, coder: &UnitCoder) -> bool {
    matches!(
        (rule, coder),
        (
            CoderRule::Boolean
                | CoderRule::Percentage
                | CoderRule::PercentageZeroWhenSilent
                | CoderRule::Picture
                | CoderRule::Grid
                | CoderRule::Text
                | CoderRule::Pose
                | CoderRule::Spectrum,
            UnitCoder::Areas(_)
        ) | (CoderRule::Servo, UnitCoder::Servo(_))
            | (CoderRule::Midi, UnitCoder::Midi(_))
            | (CoderRule::Gaze, UnitCoder::Gaze(_))
            | (CoderRule::Sliders, UnitCoder::Sliders(_))
            | (CoderRule::SpatialPointer | CoderRule::AngularPointer, UnitCoder::Pointer(_))
    )
}

#[test]
fn every_unit_gets_the_coder_its_table_names_and_it_fits_its_areas() {
    let mut made = 0;
    let mut refused = 0;
    for unit in every_unit() {
        let definition = unit.definition();
        for frames in [Frames::Absolute, Frames::Incremental] {
            for placement in [Placement::Linear, Placement::Fractional] {
                for n in [1u16, 3] {
                    for other in [false, true] {
                        let what = format!("{unit:?} {frames:?} {placement:?} channels {n} other sizes {other}");
                        let request = request(unit, frames, placement, n, other);
                        let checked = match request.check() {
                            Ok(checked) => checked,
                            Err(RequestError::FramesNotAllowed { .. }) => {
                                assert_eq!(
                                    (frames, definition.frames),
                                    (Frames::Incremental, crate::feagi_io_units::AllowedFrames::AbsoluteOnly),
                                    "{what}"
                                );
                                continue;
                            }
                            Err(RequestError::TooNarrow { .. }) => {
                                // A signed single value in fractional placement needs two columns and the table
                                // gives one; a gaze centre of one column needs two
                                let signed_single = matches!(unit, Unit::Sensor(SensorUnit::Force) | Unit::Motor(MotorUnit::RotaryMotor));
                                assert!(
                                    signed_single && placement == Placement::Fractional || unit == Unit::Motor(MotorUnit::Gaze) && other && n == 1,
                                    "{what}"
                                );
                                refused += 1;
                                continue;
                            }
                            Err(error) => panic!("{what}: {error}"),
                        };
                        let coder = checked.coder();
                        let coder = coder.unwrap_or_else(|error| panic!("{what}: {error}"));
                        made += 1;
                        assert!(kind_fits(definition.coder, &coder), "{what}: {coder:?}");
                        let areas: Vec<_> = checked.areas(0).collect();
                        let (columns, whole_width) = (coder.scratch_columns(), areas.iter().map(|a| a.size()[0] as usize).max().unwrap_or(0));
                        assert!(
                            columns >= 1 || matches!(&coder, UnitCoder::Areas(a) if a.iter().all(|c| !matches!(c, AreaCoder::Percentage(_)))),
                            "{what}"
                        );
                        match coder {
                            UnitCoder::Areas(coders) => {
                                assert_eq!(coders.len(), definition.areas.len(), "{what}");
                                assert!(coders.get(definition.areas.len() as u8).is_none(), "{what}");
                                for (index, area) in areas.iter().enumerate() {
                                    let one = coders.get(index as u8).expect("an area has its coder");
                                    assert_eq!(one.channels().get(), n, "{what}: area {index}");
                                    let per_channel = area.size()[0] / u32::from(n);
                                    match one {
                                        AreaCoder::Boolean(_) => assert!(per_channel >= 1, "{what}"),
                                        AreaCoder::Picture(layout) => {
                                            let size = area.size();
                                            assert_eq!(layout.shape().width() * u32::from(n), size[0], "{what}: area {index} width");
                                            assert_eq!(layout.shape().height(), size[1], "{what}: area {index} height");
                                            assert_eq!(layout.shape().colours().count(), size[2], "{what}: area {index} colours");
                                        }
                                        AreaCoder::Grid(layout) => {
                                            let size = area.size();
                                            assert_eq!(layout.width() * u32::from(n), size[0], "{what}: area {index} width");
                                            assert_eq!((layout.height(), layout.depth()), (size[1], size[2]), "{what}: area {index}");
                                        }
                                        AreaCoder::Text(layout) => {
                                            assert_eq!(layout.depth(), area.size()[2], "{what}: area {index} depth");
                                            assert_eq!((per_channel, area.size()[1]), (1, 1), "{what}: a text channel is one column");
                                        }
                                        AreaCoder::Pose(layout) => {
                                            let size = area.size();
                                            assert_eq!(layout.width() * u32::from(n), size[0], "{what}: area {index} width");
                                            assert_eq!((layout.height(), layout.joints()), (size[1], size[2]), "{what}: area {index}");
                                        }
                                        AreaCoder::Spectrum(layout) => {
                                            let size = area.size();
                                            assert_eq!(layout.columns() * u32::from(n), size[0], "{what}: area {index} columns");
                                            assert_eq!((layout.phase_steps(), size[2]), (size[1], 1), "{what}: area {index}");
                                        }
                                        AreaCoder::Percentage(layout) => {
                                            assert_eq!(layout.depth(), area.size()[2], "{what}: area {index} depth");
                                            assert!(
                                                layout.columns_per_channel() <= per_channel,
                                                "{what}: area {index} needs more columns than it has"
                                            );
                                            assert_eq!(
                                                layout.zero_when_silent(),
                                                definition.coder == CoderRule::PercentageZeroWhenSilent,
                                                "{what}"
                                            );
                                        }
                                    }
                                }
                                assert_eq!(columns, coders.iter().map(AreaCoder::scratch_columns).max().unwrap_or(0), "{what}");
                            }
                            UnitCoder::Servo(layout) => {
                                assert_eq!(layout.channels().get(), n, "{what}");
                                assert_eq!(columns, 4 * usize::from(n), "{what}");
                                for (area, needed) in areas.iter().zip([1u32, 2, 1]) {
                                    assert!(area.size()[0] / u32::from(n) >= needed, "{what}");
                                }
                            }
                            UnitCoder::Gaze(layout) => {
                                assert_eq!(layout.channels().get(), n, "{what}");
                                assert_eq!(columns, 3 * usize::from(n), "{what}");
                                assert_eq!(layout.centre_is_plane(), areas[0].size()[0] > 2 || areas[0].size()[1] > 1, "{what}");
                                assert!(layout.centre_is_plane() || areas[0].size()[0] / u32::from(n) >= 2, "{what}");
                            }
                            UnitCoder::Sliders(_) => assert!(columns <= whole_width, "{what}"),
                            UnitCoder::Midi(layout) => {
                                assert_eq!(layout.channels().get(), n, "{what}");
                                assert_eq!(areas.len(), 2, "{what}");
                                assert_eq!(layout.notes() * u32::from(n), areas[0].size()[0], "{what}: notes");
                                assert_eq!((MidiControl::COUNT as u32) * u32::from(n), areas[1].size()[0], "{what}: controls");
                                assert_eq!(layout.depth(), areas[1].size()[2], "{what}: depth");
                                // the notes need no scratch, the controls one column each: the unit needs the larger
                                assert_eq!(columns, MidiControl::COUNT * usize::from(n), "{what}");
                            }
                            UnitCoder::Pointer(layout) => {
                                assert_eq!(layout.channels().get(), n, "{what}");
                                // The columns of a channel are the width of the area of a channel
                                assert_eq!(columns, areas[0].size()[0] as usize, "{what}");
                            }
                        }
                    }
                }
            }
        }
    }
    // Force and Rotary Motor: fractional, both frames, both sizes, both channel counts = 8 each.
    // Gaze with a centre of one column: one channel, other sizes, both frames and placements = 4
    assert_eq!(refused, 20);
    // 37 units with a coder, 16 cases each, 8 for the fifteen that take absolute frames only, less the refused
    assert_eq!(made, 22 * 16 + 15 * 8 - 20);
}

#[test]
fn the_coder_takes_its_numbers_from_the_request() {
    let n = channels(3);
    // A muscle: one percentage area that reads 0 when silent
    let muscle = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::Muscle))
        .with_channels(n)
        .with_placement(Placement::Fractional);
    let UnitCoder::Areas(coders) = muscle
        .with_channel_size(0, [1, 1, 33])
        .and_then(|r| r.check())
        .expect("passes")
        .coder()
        .expect("coder")
    else {
        panic!("a muscle has areas")
    };
    assert_eq!(
        coders.get(0),
        Some(&AreaCoder::Percentage(
            PercentageLayout::muscle(n, Placement::Fractional, 33).expect("layout")
        ))
    );
    // Raw IMU: three areas of three signed values, each with its own depth
    let imu = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::RawImu))
        .with_channels(n)
        .with_channel_size(0, [6, 1, 11])
        .and_then(|r| r.with_channel_size(1, [6, 1, 12]))
        .and_then(|r| r.with_channel_size(2, [6, 1, 13]))
        .and_then(|r| r.check())
        .expect("passes");
    let UnitCoder::Areas(coders) = imu.coder().expect("coder") else {
        panic!("an IMU has areas")
    };
    let depths: Vec<_> = coders
        .iter()
        .map(|c| match c {
            AreaCoder::Percentage(l) => (l.values(), l.signed(), l.depth()),
            AreaCoder::Boolean(_) | AreaCoder::Picture(_) | AreaCoder::Grid(_) | AreaCoder::Text(_) | AreaCoder::Pose(_) | AreaCoder::Spectrum(_) => {
                panic!("percentage")
            }
        })
        .collect();
    assert_eq!(
        depths,
        [
            (ValueCount::Three, true, 11),
            (ValueCount::Three, true, 12),
            (ValueCount::Three, true, 13)
        ]
    );
    // Digital pins are on and off
    let pins = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::DigitalGpio))
        .with_channels(channels(4))
        .check()
        .expect("passes");
    let UnitCoder::Areas(coders) = pins.coder().expect("coder") else {
        panic!("pins have areas")
    };
    assert!(matches!(coders.get(0), Some(AreaCoder::Boolean(layout)) if layout.channels().get() == 4));
    // A servo: the depths of its three areas
    let servo = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PositionalServo))
        .with_channels(n)
        .with_placement(Placement::Fractional)
        .with_channel_size(0, [1, 1, 30])
        .and_then(|r| r.with_channel_size(1, [2, 1, 40]))
        .and_then(|r| r.with_channel_size(2, [1, 1, 50]))
        .and_then(|r| r.check())
        .expect("passes");
    let expected = ServoLayout::new(n, Placement::Fractional, 30, 40, Some(50)).expect("layout");
    assert_eq!(servo.coder(), Ok(UnitCoder::Servo(expected)));
    // A gaze: the plane is as wide as all channels together
    let gaze = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::Gaze))
        .with_channels(n)
        .with_channel_size(0, [4, 5, 1])
        .and_then(|r| r.with_channel_size(1, [1, 1, 9]))
        .and_then(|r| r.check())
        .expect("passes");
    assert_eq!(
        gaze.coder(),
        Ok(UnitCoder::Gaze(GazeLayout::new(n, Placement::Linear, [12, 5, 1], 9).expect("layout")))
    );
    // Sliders follow the frames
    let sliders = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::ImageEnhancements))
        .with_frames(Frames::Incremental)
        .check()
        .expect("passes");
    assert_eq!(
        sliders.coder(),
        Ok(UnitCoder::Sliders(
            SlidersLayout::new(Placement::Linear, Frames::Incremental, 10).expect("layout")
        ))
    );
}

#[test]
fn a_pointer_one_column_wide_is_the_speed_form() {
    let pointer = |unit: MotorUnit, frames: Frames, width: u32| {
        CorticalUnitSpawnRequest::new(Unit::Motor(unit))
            .with_frames(frames)
            .with_channel_size(0, [width, 1, 10])
            .and_then(|r| r.check())
            .expect("passes")
            .coder()
    };
    let layout = |kind, form| {
        Ok(UnitCoder::Pointer(
            PointerLayout::new(channels(1), kind, form, Placement::Linear, 10).expect("layout"),
        ))
    };
    assert_eq!(
        pointer(MotorUnit::SpatialPointer, Frames::Absolute, 3),
        layout(PointerKind::Spatial, PointerForm::Absolute)
    );
    assert_eq!(
        pointer(MotorUnit::SpatialPointer, Frames::Absolute, 1),
        layout(PointerKind::Spatial, PointerForm::AbsoluteOneColumn)
    );
    assert_eq!(
        pointer(MotorUnit::SpatialPointer, Frames::Incremental, 6),
        layout(PointerKind::Spatial, PointerForm::Incremental)
    );
    assert_eq!(
        pointer(MotorUnit::AngularPointer, Frames::Absolute, 3),
        layout(PointerKind::Angular, PointerForm::Absolute)
    );
    assert_eq!(
        pointer(MotorUnit::AngularPointer, Frames::Incremental, 6),
        layout(PointerKind::Angular, PointerForm::Incremental)
    );
}

#[test]
fn the_table_rule_matches_the_codings_of_its_areas() {
    use crate::feagi_io_units::AreaCoding;
    for unit in every_unit() {
        let definition = unit.definition();
        for area in definition.areas {
            let coding = area.coding.resolve(Frames::Absolute, Placement::Linear);
            let fits = match definition.coder {
                CoderRule::Boolean => matches!(coding, AreaCoding::Boolean),
                CoderRule::Picture => matches!(coding, AreaCoding::Picture { .. }),
                CoderRule::Grid | CoderRule::Text | CoderRule::Spectrum => matches!(coding, AreaCoding::Grid { .. }),
                CoderRule::Pose => matches!(coding, AreaCoding::Pose { .. }),
                // the notes are a grid and the controls are one unsigned value each
                CoderRule::Midi => matches!(
                    coding,
                    AreaCoding::Grid { .. }
                        | AreaCoding::Percentage {
                            values: ValueCount::One,
                            signed: false,
                            ..
                        }
                ),
                _ => matches!(coding, AreaCoding::Percentage { .. }),
            };
            assert!(fits, "{unit:?}: {:?} with {coding:?}", definition.coder);
        }
    }
    assert_eq!(Unit::Motor(MotorUnit::Muscle).definition().coder, CoderRule::PercentageZeroWhenSilent);
}

//region Depth

#[test]
fn no_area_of_the_table_that_is_read_along_its_depth_is_deeper_than_the_limit() {
    let mut deepest = 0;
    for unit in every_unit() {
        let definition = unit.definition();
        if definition.coder == CoderRule::Picture {
            continue;
        }
        for area in definition.areas {
            assert!(area.size_largest[2] <= MAX_DEPTH, "{unit:?}");
            deepest = deepest.max(area.size_largest[2]);
        }
    }
    assert_eq!(deepest, MAX_DEPTH);
}

#[test]
fn every_layout_refuses_a_depth_over_the_limit_and_takes_the_limit() {
    let n = channels(2);
    let too_deep = |depth: u32| Some(CoderError::TooDeep { depth, largest: MAX_DEPTH });
    for depth in [MAX_DEPTH + 1, 5000, u32::MAX] {
        assert_eq!(
            PercentageLayout::new(n, ValueCount::One, false, Placement::Linear, depth).err(),
            too_deep(depth)
        );
        assert_eq!(PercentageLayout::muscle(n, Placement::Linear, depth).err(), too_deep(depth));
        assert_eq!(ServoLayout::new(n, Placement::Linear, depth, 5, Some(5)).err(), too_deep(depth));
        assert_eq!(ServoLayout::new(n, Placement::Linear, 5, depth, Some(5)).err(), too_deep(depth));
        assert_eq!(ServoLayout::new(n, Placement::Linear, 5, 5, Some(depth)).err(), too_deep(depth));
        assert_eq!(GridLayout::new(n, 4, 4, depth).err(), too_deep(depth));
        assert_eq!(PoseLayout::new(n, 4, 4, depth).err(), too_deep(depth));
        assert_eq!(MidiLayout::new(n, 4, Placement::Linear, depth).err(), too_deep(depth));
        assert_eq!(GazeLayout::new(n, Placement::Linear, [4, 4, depth], 5).err(), too_deep(depth));
        assert_eq!(GazeLayout::new(n, Placement::Linear, [4, 4, 1], depth).err(), too_deep(depth));
        assert_eq!(SlidersLayout::new(Placement::Linear, Frames::Absolute, depth).err(), too_deep(depth));
        assert_eq!(
            PointerLayout::new(n, PointerKind::Spatial, PointerForm::Absolute, Placement::Linear, depth).err(),
            too_deep(depth)
        );
    }
    assert!(PercentageLayout::new(n, ValueCount::One, false, Placement::Linear, MAX_DEPTH).is_ok());
    assert!(PercentageLayout::muscle(n, Placement::Linear, MAX_DEPTH).is_ok());
    assert!(ServoLayout::new(n, Placement::Linear, MAX_DEPTH, MAX_DEPTH, Some(MAX_DEPTH)).is_ok());
    assert!(GridLayout::new(n, 4, 4, MAX_DEPTH).is_ok());
    assert!(PoseLayout::new(n, 4, 4, MAX_DEPTH).is_ok());
    assert!(MidiLayout::new(n, 4, Placement::Linear, MAX_DEPTH).is_ok());
    assert!(GazeLayout::new(n, Placement::Linear, [4, 4, 1], MAX_DEPTH).is_ok());
    assert!(SlidersLayout::new(Placement::Linear, Frames::Absolute, MAX_DEPTH).is_ok());
    assert!(PointerLayout::new(n, PointerKind::Spatial, PointerForm::Absolute, Placement::Linear, MAX_DEPTH).is_ok());
    // A depth of 0 is still its own error
    assert_eq!(
        PercentageLayout::new(n, ValueCount::One, false, Placement::Linear, 0).err(),
        Some(CoderError::NoDepth)
    );
    assert!(!CoderError::TooDeep {
        depth: 2000,
        largest: MAX_DEPTH
    }
    .to_string()
    .is_empty());
}

//endregion

#[test]
fn a_gaze_centre_registers_as_a_plane_or_as_two_deep_columns_and_decodes() {
    let n = channels(2);
    for (centre, voxels) in [
        ([2, 1, 10], [(0, 0, 0), (1, 0, 9)]),
        ([2, 1, MAX_DEPTH], [(0, 0, 0), (1, 0, MAX_DEPTH - 1)]),
        ([8, 8, 1], [(15, 0, 0), (15, 0, 0)]),
    ] {
        let sent = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::Gaze))
            .with_channels(n)
            .with_channel_size(0, centre)
            .expect("gaze has two areas");
        let mut buffer = [0; 64];
        let bytes = postcard::to_slice(&sent, &mut buffer).expect("fits");
        let request: CorticalUnitSpawnRequest = postcard::from_bytes(bytes).expect("reads back");
        assert_eq!(request, sent);
        let checked = request.check().expect("passes");
        let [width, height, depth] = centre;
        assert_eq!(checked.areas(0).next().expect("centre").size(), [width * 2, height, depth]);
        let Ok(UnitCoder::Gaze(layout)) = checked.coder() else {
            panic!("a gaze coder")
        };
        assert_eq!(layout.centre_is_plane(), depth == 1);

        let mut scratch = vec![Column::default(); layout.scratch_columns()];
        let mut states = [GazeState::new(); 2];
        let mut changed = [false; 2];
        let voxels = voxels.map(|(x, y, z)| Voxel::new(x, y, z, 1.0));
        layout
            .decode(voxels.iter(), core::iter::empty(), &mut scratch, &mut states, &mut changed)
            .expect("decodes");
        // The lowest depth is the highest value. A plane gives its place to every channel
        assert_eq!((states[0].x(), states[0].y()), (1.0, 0.0));
        assert_eq!(changed, [true, depth == 1]);
    }
}
