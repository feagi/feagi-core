//! Three checks that hold the coders to what the design promises a chip:
//! the memory every unit needs, a gaze centre of two columns, and a buffer that is one entry short.

use core::mem::size_of;
use core::num::NonZeroU16;

use feagi_io_units::coders::picture::{Colours, PictureShape};
use feagi_io_units::coders::pointer::{PointerForm, PointerKind};
use feagi_io_units::{
    AreaCoder, CoderError, Column, CorticalUnitSpawnRequest, Frames, GazeLayout, GazeState, GridLayout, Joint, JointScratch, MidiLayout, MotorUnit,
    PercentageLayout, PictureChanges, PictureLayout, Placement, PointerLayout, PointerState, PoseLayout, RequestError, SensorUnit, ServoLayout,
    ServoState, SlidersLayout, SlidersState, SpectrumColumn, SpectrumLayout, TextLayout, Unit, UnitCoder, ValueCount, Voxel,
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

//region Memory Per Unit

/// The scratch entries and the bytes of kept state a decode of this unit needs for `n` channels.
/// Kept state is what the caller holds between bursts: the values, the changed flags, and
/// for pictures the bytes of the pictures. A unit that only writes keeps nothing. The scratch a pose
/// needs is counted apart, since it is one per joint and not one per channel.
fn memory(unit: Unit, n: u16) -> (usize, usize) {
    let coder = CorticalUnitSpawnRequest::new(unit)
        .with_channels(channels(n))
        .check()
        .expect("the default request passes")
        .coder()
        .expect("the unit has a coder");
    let n = usize::from(n);
    let kept = match &coder {
        UnitCoder::Areas(areas) => areas
            .iter()
            .map(|area| match area {
                // a motor keeps the value and the changed flag of every channel, a sensor keeps nothing
                AreaCoder::Boolean(_) => {
                    if matches!(unit, Unit::Motor(_)) {
                        2 * n
                    } else {
                        0
                    }
                }
                AreaCoder::Percentage(layout) => size_of::<f32>() * layout.values_total() as usize + n,
                AreaCoder::Picture(layout) => layout.bytes_total().expect("fits") + n,
                AreaCoder::Grid(layout) => size_of::<f32>() * layout.values_total() + n,
                AreaCoder::Text(_) => n * (size_of::<Option<u32>>() + 1),
                AreaCoder::Pose(layout) => size_of::<Option<Joint>>() * layout.joints_total() + n,
                AreaCoder::Spectrum(layout) => size_of::<SpectrumColumn>() * layout.columns_total() + n,
            })
            .sum(),
        UnitCoder::Servo(_) => n * (size_of::<ServoState>() + 1),
        UnitCoder::Gaze(_) => n * (size_of::<GazeState>() + 1),
        UnitCoder::Sliders(_) => size_of::<SlidersState>(),
        UnitCoder::Pointer(_) => n * (size_of::<PointerState>() + 1),
        UnitCoder::Midi(layout) => size_of::<f32>() * layout.notes_total() + size_of::<Option<f32>>() * layout.controls_total() + n,
    };
    (coder.scratch_columns(), kept)
}

/// For one channel of the default size: scratch entries, bytes of kept state, and so the bytes a
/// channel needs in all, a scratch entry being `size_of::<Column>()` bytes. The percentage numbers
/// are the ones the design quotes: 13 for one unsigned value, 37 for gaze, 45 for a servo, 40 or 64
/// for the sliders, 21 to 61 for the pointers.
const TABLE: &[(Unit, usize, usize)] = &[
    (Unit::Sensor(SensorUnit::Infrared), 1, 5),
    (Unit::Sensor(SensorUnit::Proximity), 1, 5),
    (Unit::Sensor(SensorUnit::Shock), 1, 5),
    (Unit::Sensor(SensorUnit::Battery), 1, 5),
    (Unit::Sensor(SensorUnit::ServoEncoder), 1, 5),
    (Unit::Sensor(SensorUnit::Force), 1, 5),
    (Unit::Sensor(SensorUnit::AnalogGpio), 1, 5),
    (Unit::Sensor(SensorUnit::DigitalGpio), 0, 0),
    (Unit::Sensor(SensorUnit::CountInput), 1, 5),
    (Unit::Sensor(SensorUnit::RawImu), 6, 39),
    (Unit::Sensor(SensorUnit::SmartImu), 8, 17),
    (Unit::Sensor(SensorUnit::CartesianPosition), 3, 13),
    (Unit::Sensor(SensorUnit::SimpleVision), 0, 49_153),
    (Unit::Sensor(SensorUnit::SegmentedVision), 0, 57_353),
    (Unit::Sensor(SensorUnit::MiscInput), 0, 257),
    (Unit::Sensor(SensorUnit::TextInput), 0, 9),
    (Unit::Sensor(SensorUnit::DepthMap), 0, 16_385),
    (Unit::Sensor(SensorUnit::ObjectSegmentationInput), 0, 4_097),
    (Unit::Sensor(SensorUnit::AudioInput), 0, 4_105),
    (Unit::Sensor(SensorUnit::MidiInput), 5, 553),
    (Unit::Motor(MotorUnit::RotaryMotor), 1, 5),
    (Unit::Motor(MotorUnit::PositionalServo), 4, 13),
    (Unit::Motor(MotorUnit::Muscle), 1, 5),
    (Unit::Motor(MotorUnit::Gaze), 3, 13),
    (Unit::Motor(MotorUnit::CountOutput), 1, 5),
    (Unit::Motor(MotorUnit::ImageEnhancements), 3, 16),
    (Unit::Motor(MotorUnit::SpatialPointer), 3, 13),
    (Unit::Motor(MotorUnit::AngularPointer), 3, 13),
    (Unit::Motor(MotorUnit::SimpleVisionOutput), 0, 49_153),
    (Unit::Motor(MotorUnit::MiscOutput), 0, 257),
    (Unit::Motor(MotorUnit::TextOutput), 0, 9),
    (Unit::Motor(MotorUnit::ObjectSegmentationOutput), 0, 4_097),
    (Unit::Motor(MotorUnit::PoseEstimation), 0, 273),
    (Unit::Motor(MotorUnit::AudioOutput), 0, 4_105),
    (Unit::Motor(MotorUnit::MidiOutput), 5, 553),
    (Unit::Motor(MotorUnit::DigitalGpioOutput), 0, 2),
    (Unit::Motor(MotorUnit::AnalogGpioOutput), 1, 5),
];

#[test]
fn every_unit_needs_the_memory_the_table_says() {
    // the sizes of the pieces: a scratch entry, and the state kept for one channel (the sliders: one per unit)
    let sizes = [
        ("Column", size_of::<Column>(), 8),
        ("ServoState", size_of::<ServoState>(), 12),
        ("GazeState", size_of::<GazeState>(), 12),
        ("SlidersState", size_of::<SlidersState>(), 16),
        ("PointerState", size_of::<PointerState>(), 12),
        ("Option<Joint>", size_of::<Option<Joint>>(), 16),
        ("JointScratch", size_of::<JointScratch>(), 28),
        ("SpectrumColumn", size_of::<SpectrumColumn>(), 8),
        ("Option<f32>", size_of::<Option<f32>>(), 8),
    ];
    for (name, found, expected) in sizes {
        println!("size_of {name}: {found} bytes");
        assert_eq!(found, expected, "{name}");
    }
    assert_eq!(TABLE.len(), every_unit().len());
    println!(
        "{:<40} {:>9} {:>9} {:>12}",
        "unit (one channel, default size)", "scratch", "kept", "bytes"
    );
    for (unit, scratch, kept) in TABLE {
        assert!(every_unit().contains(unit), "{unit:?} is not a unit");
        let (found_scratch, found_kept) = memory(*unit, 1);
        let bytes = found_scratch * size_of::<Column>() + found_kept;
        println!("{:<40} {:>9} {:>9} {:>12}", format!("{unit:?}"), found_scratch, found_kept, bytes);
        assert_eq!((found_scratch, found_kept), (*scratch, *kept), "{unit:?}");
    }
}

/// Three channels need three times as much of everything, except that the sliders are one per unit.
#[test]
fn memory_grows_with_the_channels() {
    for (unit, ..) in TABLE {
        let (one_scratch, one_kept) = memory(*unit, 1);
        let (three_scratch, three_kept) = memory(*unit, 3);
        if matches!(unit, Unit::Motor(MotorUnit::ImageEnhancements)) {
            assert_eq!((three_scratch, three_kept), (one_scratch, one_kept), "{unit:?}");
        } else {
            assert_eq!((three_scratch, three_kept), (3 * one_scratch, 3 * one_kept), "{unit:?}");
        }
    }
}

//endregion

//region Gaze Centre Of Two Columns

fn gaze_request(size: [u32; 3], n: u16) -> CorticalUnitSpawnRequest {
    CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::Gaze))
        .with_channels(channels(n))
        .with_channel_size(0, size)
        .expect("the unit has an area 0")
}

/// The table lets the centre of a gaze be 1 deep (its largest depth is 1), so a centre of two columns
/// is 2 x 1 x 1 through a request. With one column of the centre alone, the other value stays.
#[test]
fn a_gaze_centre_of_two_columns_is_accepted_through_a_request_and_both_columns_are_read() {
    for n in [1u16] {
        let UnitCoder::Gaze(layout) = gaze_request([2, 1, 1], n).check().expect("2 x 1 x 1 passes").coder().expect("coder") else {
            panic!("gaze has a gaze coder")
        };
        assert!(!layout.centre_is_plane());
        let read = |voxels: &[Voxel]| {
            let mut scratch = vec![Column::default(); layout.scratch_columns()];
            let mut states = vec![GazeState::new(); usize::from(n)];
            let mut changed = vec![false; usize::from(n)];
            layout
                .decode(voxels.iter(), [].iter(), &mut scratch, &mut states, &mut changed)
                .expect("decodes");
            (states, changed)
        };
        // Channel 0 owns columns 0 and 1, the last channel the two before the end of the area
        for channel in 0..usize::from(n) {
            let first = 2 * channel as u32;
            let (states, changed) = read(&[Voxel::new(first, 0, 0, 1.0)]);
            assert_eq!(
                (states[channel].x(), states[channel].y()),
                (1.0, 0.5),
                "{n} channels, column {first} alone"
            );
            assert!(changed[channel]);
            let (states, _) = read(&[Voxel::new(first + 1, 0, 0, 1.0)]);
            assert_eq!(
                (states[channel].x(), states[channel].y()),
                (0.5, 1.0),
                "{n} channels, column {} alone",
                first + 1
            );
        }
    }
}

/// Two channels of 2 x 1 x 1 make an area 4 wide, which is a plane as in the old core, whose check looks at the whole area.
#[test]
fn two_channels_of_two_columns_at_depth_one_are_a_plane() {
    let UnitCoder::Gaze(layout) = gaze_request([2, 1, 1], 2).check().expect("passes").coder().expect("coder") else {
        panic!("gaze has a gaze coder")
    };
    assert!(layout.centre_is_plane());
}

/// With a deeper centre, which a layout can be given directly, the columns read the depth: the top is 1, the last Z is 0.
#[test]
fn both_columns_of_a_gaze_centre_are_read_at_every_depth() {
    for depth in [1, 5, 10] {
        for n in [1u16, 2] {
            if depth == 1 && n == 2 {
                continue; // an area 4 wide and 1 deep is a plane
            }
            let layout = GazeLayout::new(channels(n), Placement::Linear, [2 * u32::from(n), 1, depth], 10).expect("layout");
            assert!(!layout.centre_is_plane());
            let last = u32::from(n - 1);
            let centre = [Voxel::new(2 * last, 0, 0, 1.0), Voxel::new(2 * last + 1, 0, depth - 1, 1.0)];
            let mut scratch = vec![Column::default(); layout.scratch_columns()];
            let mut states = vec![GazeState::new(); usize::from(n)];
            let mut changed = vec![false; usize::from(n)];
            layout
                .decode(centre.iter(), [].iter(), &mut scratch, &mut states, &mut changed)
                .expect("decodes");
            let channel = usize::from(n) - 1;
            // a depth of 1 has only the top
            assert_eq!(
                (states[channel].x(), states[channel].y()),
                (1.0, if depth == 1 { 1.0 } else { 0.0 }),
                "depth {depth}, {n} channels"
            );
            assert!(changed[channel]);
        }
    }
}

#[test]
fn a_gaze_centre_of_one_column_is_refused_as_too_narrow() {
    let error = gaze_request([1, 1, 1], 1).check().unwrap_err();
    assert_eq!(
        error,
        RequestError::TooNarrow {
            area: 0,
            width: 1,
            needed: 2
        }
    );
    // and a centre deeper than the table allows is refused for its depth, not for its width
    assert!(matches!(
        gaze_request([2, 1, 2], 1).check(),
        Err(RequestError::SizeAboveLimit { area: 0, largest: 1, .. })
    ));
}

//endregion

//region One Entry Short

fn short(error: Result<(), CoderError>, needed: usize) {
    assert_eq!(error, Err(CoderError::BufferTooSmall { needed: needed as u32 }));
}

/// Calls `decode` with each buffer one entry short in turn (the others as long as they must be)
/// and checks the error names how many entries that buffer needs.
#[test]
fn every_decoder_names_the_entries_a_short_buffer_lacks() {
    let none: [Voxel; 0] = [];
    let n = 3usize;

    // Percentage: columns, values, changed flags, for every shape of channel
    for (values, signed, placement) in [
        (ValueCount::One, false, Placement::Linear),
        (ValueCount::Three, false, Placement::Linear),
        (ValueCount::One, true, Placement::Linear),
        (ValueCount::Two, true, Placement::Fractional),
    ] {
        let layout = PercentageLayout::new(channels(n as u16), values, signed, placement, 10).expect("layout");
        let (columns, vals, flags) = (layout.scratch_columns(), layout.values_total() as usize, n);
        let run = |c: usize, v: usize, f: usize| layout.decode(none.iter(), &mut vec![Column::default(); c], &mut vec![0.0; v], &mut vec![false; f]);
        assert_eq!(run(columns, vals, flags), Ok(()));
        short(run(columns - 1, vals, flags), columns);
        short(run(columns, vals - 1, flags), vals);
        short(run(columns, vals, flags - 1), flags);
    }

    // Gaze: three columns, a state and a flag per channel
    let gaze = GazeLayout::new(channels(n as u16), Placement::Linear, [2, 1, 10], 10).expect("layout");
    let run = |c: usize, s: usize, f: usize| {
        gaze.decode(
            none.iter(),
            none.iter(),
            &mut vec![Column::default(); c],
            &mut vec![GazeState::new(); s],
            &mut vec![false; f],
        )
    };
    assert_eq!(run(3 * n, n, n), Ok(()));
    short(run(3 * n - 1, n, n), 3 * n);
    short(run(3 * n, n - 1, n), n);
    short(run(3 * n, n, n - 1), n);

    // Servo: four columns, a state and a flag per channel
    let servo = ServoLayout::new(channels(n as u16), Placement::Linear, 10, 10, Some(10)).expect("layout");
    let run = |c: usize, s: usize, f: usize| {
        servo.decode(
            none.iter(),
            none.iter(),
            none.iter(),
            &mut vec![Column::default(); c],
            &mut vec![ServoState::new(); s],
            &mut vec![false; f],
        )
    };
    assert_eq!(run(4 * n, n, n), Ok(()));
    short(run(4 * n - 1, n, n), 4 * n);
    short(run(4 * n, n - 1, n), n);
    short(run(4 * n, n, n - 1), n);

    // Pointers: the columns of the form, a state and a flag per channel
    for (form, columns) in [
        (PointerForm::Absolute, 3),
        (PointerForm::Incremental, 6),
        (PointerForm::AbsoluteOneColumn, 1),
    ] {
        let pointer = PointerLayout::new(channels(n as u16), PointerKind::Spatial, form, Placement::Linear, 10).expect("layout");
        let run = |c: usize, s: usize, f: usize| {
            pointer.decode(
                none.iter(),
                &mut vec![Column::default(); c],
                &mut vec![PointerState::default(); s],
                &mut vec![false; f],
            )
        };
        assert_eq!(run(columns * n, n, n), Ok(()), "{form:?}");
        short(run(columns * n - 1, n, n), columns * n);
        short(run(columns * n, n - 1, n), n);
        short(run(columns * n, n, n - 1), n);
    }

    // Sliders: three columns when absolute, six when incremental
    for (frames, columns) in [(Frames::Absolute, 3), (Frames::Incremental, 6)] {
        let sliders = SlidersLayout::new(Placement::Linear, frames, 10).expect("layout");
        let run = |c: usize| {
            sliders
                .decode(none.iter(), &mut vec![Column::default(); c], &mut SlidersState::new())
                .map(|_| ())
        };
        assert_eq!(run(columns), Ok(()));
        short(run(columns - 1), columns);
    }

    // Pictures: the bytes of every channel, a flag per channel
    let shape = PictureShape::new(4, 3, Colours::Rgb).expect("shape");
    let pictures = PictureLayout::new(channels(n as u16), shape).expect("layout");
    let bytes = 4 * 3 * 3 * n;
    let run = |b: usize, f: usize| pictures.decode(none.iter(), &mut vec![0; b], &mut vec![false; f]);
    assert_eq!(run(bytes, n), Ok(()));
    short(run(bytes - 1, n), bytes);
    short(run(bytes, n - 1), n);

    // Grids: the values of every channel, a flag per channel
    let grids = GridLayout::new(channels(n as u16), 4, 3, 2).expect("layout");
    let values = 4 * 3 * 2 * n;
    let run = |v: usize, f: usize| grids.decode(none.iter(), &mut vec![0.0; v], &mut vec![false; f]);
    assert_eq!(run(values, n), Ok(()));
    short(run(values - 1, n), values);
    short(run(values, n - 1), n);

    // Text: a token and a flag per channel
    let text = TextLayout::new(channels(n as u16), 16).expect("layout");
    let run = |t: usize, f: usize| text.decode(none.iter(), &mut vec![None; t], &mut vec![false; f]);
    assert_eq!(run(n, n), Ok(()));
    short(run(n - 1, n), n);
    short(run(n, n - 1), n);

    // Poses: a scratch entry per joint, a joint per joint and channel, a flag per channel
    let pose = PoseLayout::new(channels(n as u16), 4, 3, 5).expect("layout");
    let run = |s: usize, j: usize, f: usize| {
        pose.decode(
            none.iter(),
            &mut vec![JointScratch::default(); s],
            &mut vec![None; j],
            &mut vec![false; f],
        )
    };
    assert_eq!(run(5, 5 * n, n), Ok(()));
    short(run(4, 5 * n, n), 5);
    short(run(5, 5 * n - 1, n), 5 * n);
    short(run(5, 5 * n, n - 1), n);

    // Spectra: a column per channel and column, a flag per channel
    let spectra = SpectrumLayout::new(channels(n as u16), 4, 3).expect("layout");
    let run = |c: usize, f: usize| spectra.decode(none.iter(), &mut vec![SpectrumColumn::default(); c], &mut vec![false; f]);
    assert_eq!(run(4 * n, n), Ok(()));
    short(run(4 * n - 1, n), 4 * n);
    short(run(4 * n, n - 1), n);

    // MIDI: a strength per note, a level per control, five scratch columns and a flag per channel
    let midi = MidiLayout::new(channels(n as u16), 6, Placement::Linear, 10).expect("layout");
    let run = |notes: usize, levels: usize, columns: usize, f: usize| {
        midi.decode(
            none.iter(),
            none.iter(),
            &mut vec![0.0; notes],
            &mut vec![None; levels],
            &mut vec![Column::default(); columns],
            &mut vec![false; f],
        )
    };
    assert_eq!(run(6 * n, 5 * n, 5 * n, n), Ok(()));
    short(run(6 * n - 1, 5 * n, 5 * n, n), 6 * n);
    short(run(6 * n, 5 * n - 1, 5 * n, n), 5 * n);
    short(run(6 * n, 5 * n, 5 * n - 1, n), 5 * n);
    short(run(6 * n, 5 * n, 5 * n, n - 1), n);
}

/// The changed pixels step keeps only its limits: the two pictures are the caller's, and no scratch is asked for.
#[test]
fn changed_pixels_need_the_two_pictures_and_no_scratch() {
    let shape = PictureShape::new(640, 480, Colours::Rgb).expect("shape");
    let step = PictureChanges::new(shape, 10..=255, 0.0..=1.0).expect("limits");
    let bytes = shape.bytes().expect("fits");
    println!(
        "changed pixels of 640 x 480 x 3: {} bytes kept, two pictures of {bytes}",
        size_of_val(&step)
    );
    assert!(size_of_val(&step) <= 24);
}

/// What a pose decode keeps for one channel at the default size, the scratch of one joint apart.
#[test]
fn a_pose_needs_one_scratch_entry_per_joint() {
    let pose = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PoseEstimation))
        .check()
        .expect("the default request passes")
        .coder()
        .expect("the unit has a coder");
    let UnitCoder::Areas(coders) = pose else { panic!("areas") };
    let Some(AreaCoder::Pose(layout)) = coders.get(0) else {
        panic!("a pose")
    };
    assert_eq!((layout.joints(), layout.scratch_joints(), layout.joints_total()), (17, 17, 17));
    println!(
        "a pose of 17 joints: scratch {} bytes",
        layout.scratch_joints() * size_of::<JointScratch>()
    );
    assert_eq!(layout.scratch_columns(), 0);
}

//endregion
