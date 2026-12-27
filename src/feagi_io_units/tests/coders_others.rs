//! The boolean, servo, gaze, slider and pointer coders, with numbers worked out from their rules.

use core::num::NonZeroU16;

use crate::feagi_io_units::coders::boolean::BooleanLayout;
use crate::feagi_io_units::coders::gaze::{GazeCommands, GazeLayout, GazeState};
use crate::feagi_io_units::coders::pointer::{PointerForm, PointerKind, PointerLayout, PointerState};
use crate::feagi_io_units::coders::servo::{ServoLayout, ServoState, DEFAULT_STEP};
use crate::feagi_io_units::coders::sliders::{SlidersLayout, SlidersState};
use crate::feagi_io_units::coders::{CoderError, Column, SinkFull, Voxel};
use crate::feagi_io_units::coding::{Frames, Placement};

fn channels(n: u16) -> NonZeroU16 {
    NonZeroU16::new(n).unwrap()
}

fn voxels(list: &[(u32, u32)]) -> Vec<Voxel> {
    list.iter().map(|&(x, z)| Voxel::new(x, 0, z, 1.0)).collect()
}

//region Boolean

#[test]
fn boolean_writes_one_voxel_per_channel_at_its_column() {
    let l = BooleanLayout::new(channels(3));
    let mut out = Vec::new();
    for (channel, on) in [(0u16, true), (1, false), (2, true)] {
        l.encode(channel, on, |v| {
            out.push((v.xyz(), v.strength_value()));
            Ok(())
        })
        .unwrap();
    }
    assert_eq!(out, [([0, 0, 0], 1.0), ([1, 0, 0], 0.0), ([2, 0, 0], 1.0)]);
}

#[test]
fn boolean_refuses_an_unknown_channel_and_a_full_sink() {
    let l = BooleanLayout::new(channels(2));
    assert_eq!(l.encode(2, true, |_| Ok(())), Err(CoderError::UnknownChannel { channel: 2 }));
    assert_eq!(l.encode(0, true, |_| Err(SinkFull)), Err(CoderError::SinkFull));
}

//endregion

//region Servo

struct ServoRun {
    scratch: Vec<Column>,
    states: Vec<ServoState>,
    changed: Vec<bool>,
}

impl ServoRun {
    fn new(channels: usize) -> Self {
        Self {
            scratch: vec![Column::default(); channels * 4],
            states: vec![ServoState::new(); channels],
            changed: vec![false; channels],
        }
    }

    fn decode(&mut self, l: &ServoLayout, absolute: &[(u32, u32)], incremental: &[(u32, u32)], speed: &[(u32, u32)]) {
        let (a, i, s) = (voxels(absolute), voxels(incremental), voxels(speed));
        l.decode(a.iter(), i.iter(), s.iter(), &mut self.scratch, &mut self.states, &mut self.changed)
            .unwrap();
    }
}

fn servo(speed: Option<u32>) -> ServoLayout {
    ServoLayout::new(channels(2), Placement::Linear, 10, 10, speed).unwrap()
}

#[test]
fn servo_starts_at_half_with_speed_zero() {
    let state = ServoState::new();
    assert_eq!((state.target(), state.speed(), state.speed_was_set()), (0.5, 0.0, false));
    assert_eq!(servo(None).step(), DEFAULT_STEP);
    assert_eq!(DEFAULT_STEP, 0.002);
}

#[test]
fn servo_speed_becomes_full_at_the_first_activity_of_the_channel() {
    let l = servo(Some(10));
    let mut run = ServoRun::new(2);
    run.decode(&l, &[], &[], &[]);
    assert_eq!(run.states[0].speed(), 0.0);
    run.decode(&l, &[(0, 4)], &[], &[]);
    assert_eq!((run.states[0].speed(), run.states[0].speed_was_set()), (1.0, false));
    assert_eq!(run.states[1].speed(), 0.0);
}

#[test]
fn servo_absolute_sets_the_target_and_wins_over_incremental() {
    let l = servo(None);
    let mut run = ServoRun::new(2);
    run.decode(&l, &[(0, 4)], &[(0, 0)], &[]);
    assert_eq!(run.states[0].target(), 1.0 - 4.0f32 / (9.0 * 1.0));
    assert_eq!(run.changed, [true, false]);
    assert_eq!(run.states[1].target(), 0.5);
}

#[test]
fn servo_incremental_moves_by_the_step_and_stays_in_range() {
    let l = servo(None);
    let mut run = ServoRun::new(2);
    // forward at full strength is column 0 of channel 0; backward is column 1
    run.decode(&l, &[], &[(0, 0)], &[]);
    assert_eq!(run.states[0].target(), 0.5 + 1.0 * 0.002f32);
    run.decode(&l, &[], &[(1, 0)], &[]);
    assert_eq!(run.states[0].target(), 0.5 + 1.0 * 0.002f32 + (0.0 - 1.0) * 0.002f32);
    // channel 1 sits at columns 2 and 3
    run.decode(&l, &[], &[(2, 0), (3, 9)], &[]);
    assert_eq!(run.states[1].target(), 0.5 + (1.0 - 0.0) * 0.002f32);
    // at the top it stays at 1.0
    run.decode(&l, &[(0, 0)], &[], &[]);
    run.decode(&l, &[], &[(0, 0)], &[]);
    assert_eq!(run.states[0].target(), 1.0);
    // at the bottom it stays at 0.0
    run.decode(&l, &[(0, 9)], &[], &[]);
    run.decode(&l, &[], &[(1, 0)], &[]);
    assert_eq!(run.states[0].target(), 0.0);
}

#[test]
fn servo_tells_which_area_fired_and_how_far_it_stepped() {
    let l = servo(Some(10)).with_step(0.1).unwrap();
    let mut run = ServoRun::new(2);
    let fired = |s: &ServoState| (s.absolute_fired(), s.incremental_fired(), s.speed_fired());
    run.decode(&l, &[], &[], &[(0, 4)]);
    assert_eq!((fired(&run.states[0]), run.states[0].step()), ((false, false, true), 0.0));
    run.decode(&l, &[(0, 0)], &[], &[]);
    assert_eq!((fired(&run.states[0]), run.states[0].step()), ((true, false, false), 0.0));
    // At the end of the range the target stays, and the step is still told
    run.decode(&l, &[], &[(0, 0)], &[]);
    assert_eq!(fired(&run.states[0]), (false, true, false));
    assert_eq!((run.states[0].target(), run.states[0].step()), (1.0, 0.1));
    run.decode(&l, &[], &[], &[]);
    assert_eq!((fired(&run.states[0]), run.states[0].step()), ((false, false, false), 0.0));
}

#[test]
fn servo_step_can_be_set_and_is_checked() {
    let l = servo(None).with_step(0.1).unwrap();
    let mut run = ServoRun::new(2);
    run.decode(&l, &[], &[(0, 0)], &[]);
    assert_eq!(run.states[0].target(), 0.5 + 1.0 * 0.1f32);
    for bad in [0.0, -0.1, 1.5, f32::NAN, f32::INFINITY] {
        assert_eq!(servo(None).with_step(bad), Err(CoderError::BadStep));
    }
    assert!(servo(None).with_step(1.0).is_ok());
}

#[test]
fn servo_speed_area_keeps_a_set_speed_over_later_bursts() {
    let l = servo(Some(10));
    let mut run = ServoRun::new(2);
    run.decode(&l, &[(0, 0)], &[], &[]);
    run.decode(&l, &[], &[], &[(0, 9)]);
    assert_eq!((run.states[0].speed(), run.states[0].speed_was_set()), (0.0, true));
    assert_eq!(run.states[0].target(), 1.0);
    run.decode(&l, &[(0, 9)], &[], &[]);
    assert_eq!((run.states[0].speed(), run.states[0].target()), (0.0, 0.0));
    assert_eq!(run.changed, [true, false]);
}

#[test]
fn servo_without_a_speed_area_ignores_speed_voxels() {
    let l = servo(None);
    let mut run = ServoRun::new(2);
    run.decode(&l, &[], &[], &[(0, 9)]);
    assert_eq!(run.changed, [false, false]);
    assert!(!run.states[0].speed_was_set());
}

#[test]
fn servo_voxels_outside_the_area_are_skipped_and_the_absolute_depth_limits_incremental() {
    let l = ServoLayout::new(channels(1), Placement::Linear, 5, 10, None).unwrap();
    let mut run = ServoRun::new(1);
    // z 7 is inside the incremental area but not inside the absolute one, whose depth limits both
    run.decode(&l, &[(1, 0), (0, 5)], &[(0, 7), (2, 0)], &[]);
    assert_eq!(run.changed, [false]);
    let a = [Voxel::new(0, 1, 0, 1.0), Voxel::new(0, 0, 0, 0.0)];
    let none: Vec<Voxel> = Vec::new();
    l.decode(a.iter(), none.iter(), none.iter(), &mut run.scratch, &mut run.states, &mut run.changed)
        .unwrap();
    assert_eq!(run.changed, [false]);
}

#[test]
fn servo_layout_refuses_a_zero_depth_and_short_buffers() {
    assert_eq!(ServoLayout::new(channels(1), Placement::Linear, 0, 5, None), Err(CoderError::NoDepth));
    assert_eq!(ServoLayout::new(channels(1), Placement::Linear, 5, 5, Some(0)), Err(CoderError::NoDepth));
    let l = servo(None);
    let mut run = ServoRun::new(2);
    let none: Vec<Voxel> = Vec::new();
    let mut short = vec![Column::default(); 7];
    assert_eq!(
        l.decode(none.iter(), none.iter(), none.iter(), &mut short, &mut run.states, &mut run.changed),
        Err(CoderError::BufferTooSmall { needed: 8 })
    );
}

//endregion

//region Gaze

struct GazeRun {
    scratch: Vec<Column>,
    states: Vec<GazeState>,
    changed: Vec<bool>,
}

impl GazeRun {
    fn new(channels: usize) -> Self {
        Self {
            scratch: vec![Column::default(); channels * 3],
            states: vec![GazeState::new(); channels],
            changed: vec![false; channels],
        }
    }

    fn decode(&mut self, l: &GazeLayout, centre: &[Voxel], size: &[Voxel]) {
        l.decode(centre.iter(), size.iter(), &mut self.scratch, &mut self.states, &mut self.changed)
            .unwrap();
    }
}

#[test]
fn gaze_starts_at_half() {
    let state = GazeState::new();
    assert_eq!((state.x(), state.y(), state.size()), (0.5, 0.5, 0.5));
}

#[test]
fn gaze_centre_as_two_columns_and_a_size() {
    let l = GazeLayout::new(channels(1), Placement::Linear, [2, 1, 10], 10).unwrap();
    assert!(!l.centre_is_plane());
    let mut run = GazeRun::new(1);
    run.decode(&l, &voxels(&[(0, 0), (1, 9)]), &voxels(&[(0, 0)]));
    assert_eq!((run.states[0].x(), run.states[0].y(), run.states[0].size()), (1.0, 0.0, 1.0));
    // a burst with only the size keeps the centre
    run.decode(&l, &[], &voxels(&[(0, 9)]));
    assert_eq!((run.states[0].x(), run.states[0].y(), run.states[0].size()), (1.0, 0.0, 0.0));
    // a silent burst changes nothing and flags nothing new
    run.changed = vec![false];
    run.decode(&l, &[], &[]);
    assert_eq!(run.changed, [false]);
}

/// What was commanded, as x, y and size
fn taken(state: &mut GazeState) -> [Option<f32>; 3] {
    let GazeCommands { x, y, size } = state.take_commands();
    [x, y, size]
}

#[test]
fn gaze_says_which_numbers_were_commanded_until_it_is_taken() {
    let l = GazeLayout::new(channels(1), Placement::Linear, [2, 1, 10], 10).unwrap();
    let mut run = GazeRun::new(1);
    run.decode(&l, &voxels(&[(0, 0)]), &[]);
    run.decode(&l, &[], &voxels(&[(0, 0)]));
    assert_eq!(taken(&mut run.states[0]), [Some(1.0), None, Some(1.0)]);
    assert_eq!(taken(&mut run.states[0]), [None; 3]);
    run.decode(&l, &voxels(&[(1, 0)]), &[]);
    assert_eq!(taken(&mut run.states[0]), [None, Some(1.0), None]);
    assert_eq!((run.states[0].x(), run.states[0].y(), run.states[0].size()), (1.0, 1.0, 1.0));
}

#[test]
fn gaze_states_are_equal_by_their_numbers_whatever_was_commanded() {
    let l = GazeLayout::new(channels(1), Placement::Linear, [2, 1, 10], 10).unwrap();
    let mut run = GazeRun::new(1);
    run.decode(&l, &voxels(&[(0, 0), (1, 9)]), &voxels(&[(0, 0)]));
    let mut before = run.states[0];
    assert_eq!(taken(&mut run.states[0]), [Some(1.0), Some(0.0), Some(1.0)]);
    assert_eq!(run.states[0], before, "one with flags, one without");
    assert_eq!(taken(&mut before), [Some(1.0), Some(0.0), Some(1.0)]);
    assert_eq!(run.states[0], before);
    assert_eq!(run.states[0], GazeState::from_numbers(1.0, 0.0, 1.0));
    // One number differs, with the same flags
    for (centre, size) in [([(0, 9), (1, 9)], 0), ([(0, 0), (1, 0)], 0), ([(0, 0), (1, 9)], 9)] {
        let mut other = GazeRun::new(1);
        other.decode(&l, &voxels(&centre), &voxels(&[(0, size)]));
        assert_ne!(other.states[0], run.states[0]);
        assert!(taken(&mut other.states[0]).iter().all(Option::is_some));
    }
}

#[test]
fn gaze_centre_as_a_plane_averages_the_places_for_every_channel() {
    let l = GazeLayout::new(channels(2), Placement::Linear, [5, 3, 1], 10).unwrap();
    assert!(l.centre_is_plane());
    let mut run = GazeRun::new(2);
    let centre = [
        Voxel::new(4, 0, 0, 1.0),
        Voxel::new(4, 2, 0, 1.0),
        Voxel::new(0, 0, 0, 0.0),
        Voxel::new(5, 0, 0, 1.0),
        Voxel::new(0, 3, 0, 1.0),
    ];
    run.decode(&l, &centre, &[]);
    // x: (4/4 + 4/4) / 2; y: (0/2 + 2/2) / 2
    for state in &run.states {
        assert_eq!((state.x(), state.y()), (1.0, 0.5));
    }
    assert_eq!(run.changed, [true, true]);
    run.decode(&l, &[Voxel::new(0, 2, 0, 1.0)], &[]);
    assert_eq!((run.states[1].x(), run.states[1].y()), (0.0, 1.0));
}

#[test]
fn gaze_a_plane_one_wide_has_x_zero() {
    let l = GazeLayout::new(channels(1), Placement::Linear, [1, 3, 1], 10).unwrap();
    assert!(l.centre_is_plane());
    let mut run = GazeRun::new(1);
    run.decode(&l, &[Voxel::new(0, 1, 0, 1.0)], &[]);
    assert_eq!((run.states[0].x(), run.states[0].y()), (0.0, 0.5));
}

#[test]
fn gaze_a_plane_with_only_silent_voxels_leaves_the_centre_and_reads_the_size() {
    let l = GazeLayout::new(channels(1), Placement::Linear, [8, 8, 1], 10).unwrap();
    let mut run = GazeRun::new(1);
    run.decode(&l, &[Voxel::new(3, 0, 0, 0.0)], &voxels(&[(0, 3)]));
    assert_eq!((run.states[0].x(), run.states[0].y()), (0.5, 0.5));
    assert_eq!(run.states[0].size(), 1.0 - 3.0f32 / (9.0 * 1.0));
    assert_eq!(run.changed, [true]);
}

#[test]
fn gaze_a_depth_one_centre_two_wide_is_two_columns() {
    assert!(!GazeLayout::new(channels(1), Placement::Linear, [2, 1, 1], 4).unwrap().centre_is_plane());
    assert!(GazeLayout::new(channels(1), Placement::Linear, [3, 1, 1], 4).unwrap().centre_is_plane());
    assert!(GazeLayout::new(channels(1), Placement::Linear, [2, 2, 1], 4).unwrap().centre_is_plane());
    assert!(!GazeLayout::new(channels(1), Placement::Linear, [5, 5, 2], 4).unwrap().centre_is_plane());
    assert_eq!(GazeLayout::new(channels(1), Placement::Linear, [2, 1, 0], 4), Err(CoderError::NoDepth));
    assert_eq!(GazeLayout::new(channels(1), Placement::Linear, [0, 1, 1], 4), Err(CoderError::BadLayout));
}

//endregion

//region Sliders

#[test]
fn sliders_absolute_set_each_slider_on_its_column() {
    let l = SlidersLayout::new(Placement::Linear, Frames::Absolute, 10).unwrap();
    let mut state = SlidersState::new();
    let mut scratch = vec![Column::default(); l.scratch_columns()];
    assert_eq!(
        (state.difference(), state.difference_upper(), state.brightness(), state.contrast()),
        (0.5, 0.5, 0.5, 0.5)
    );
    let fired = l.decode(voxels(&[(0, 0), (1, 9)]).iter(), &mut scratch, &mut state).unwrap();
    assert!(fired);
    assert_eq!(
        (state.difference(), state.difference_upper(), state.brightness(), state.contrast()),
        (1.0, 1.0, 0.0, 0.5)
    );
}

#[test]
fn sliders_incremental_add_up_less_down_and_stay_in_range() {
    let l = SlidersLayout::new(Placement::Linear, Frames::Incremental, 10).unwrap();
    assert_eq!(l.scratch_columns(), 6);
    let mut state = SlidersState::new();
    let mut scratch = vec![Column::default(); 6];
    // brightness up at z6 -> 1 - 6/9
    l.decode(voxels(&[(2, 6)]).iter(), &mut scratch, &mut state).unwrap();
    assert_eq!(state.brightness(), 0.5 + (1.0 - 6.0f32 / (9.0 * 1.0)));
    assert_eq!((state.difference(), state.contrast()), (0.5, 0.5));
    // full increase clamps at 1 and sets the upper limit of the difference
    l.decode(voxels(&[(0, 0)]).iter(), &mut scratch, &mut state).unwrap();
    l.decode(voxels(&[(0, 0)]).iter(), &mut scratch, &mut state).unwrap();
    assert_eq!((state.difference(), state.difference_upper()), (1.0, 1.0));
}

#[test]
fn sliders_a_step_of_zero_still_counts_as_a_change() {
    let l = SlidersLayout::new(Placement::Linear, Frames::Incremental, 10).unwrap();
    let mut state = SlidersState::new();
    let mut scratch = vec![Column::default(); 6];
    // contrast up and down at z0 cancel; brightness up at the last z is worth 0
    assert_eq!(l.decode(voxels(&[(4, 0), (5, 0)]).iter(), &mut scratch, &mut state), Ok(true));
    assert_eq!(state.contrast(), 0.5);
    assert_eq!(l.decode(voxels(&[(2, 9)]).iter(), &mut scratch, &mut state), Ok(true));
    assert_eq!(state.brightness(), 0.5);
}

#[test]
fn sliders_silence_and_short_buffers() {
    let l = SlidersLayout::new(Placement::Linear, Frames::Absolute, 10).unwrap();
    let mut state = SlidersState::new();
    let mut scratch = vec![Column::default(); 3];
    let skipped = [
        Voxel::new(3, 0, 0, 1.0),
        Voxel::new(0, 1, 0, 1.0),
        Voxel::new(0, 0, 10, 1.0),
        Voxel::new(0, 0, 0, 0.0),
    ];
    assert_eq!(l.decode(skipped.iter(), &mut scratch, &mut state), Ok(false));
    assert_eq!(state, SlidersState::new());
    let mut short = vec![Column::default(); 2];
    assert_eq!(
        l.decode(skipped.iter(), &mut short, &mut state),
        Err(CoderError::BufferTooSmall { needed: 3 })
    );
    assert_eq!(SlidersLayout::new(Placement::Linear, Frames::Absolute, 0), Err(CoderError::NoDepth));
}

/// Which sliders were commanded, as difference, brightness and contrast
fn commanded(state: &SlidersState) -> [bool; 3] {
    [state.difference_commanded(), state.brightness_commanded(), state.contrast_commanded()]
}

#[test]
fn sliders_say_which_were_commanded_until_it_is_taken() {
    let l = SlidersLayout::new(Placement::Linear, Frames::Absolute, 10).unwrap();
    let mut state = SlidersState::try_new(0.0, 0.25, 1.0, 0.5).unwrap();
    let mut scratch = vec![Column::default(); 3];
    // The value the brightness already has, then the contrast alone: both count, the difference does not
    l.decode(voxels(&[(1, 0)]).iter(), &mut scratch, &mut state).unwrap();
    l.decode(voxels(&[(2, 0)]).iter(), &mut scratch, &mut state).unwrap();
    l.decode(voxels(&[]).iter(), &mut scratch, &mut state).unwrap();
    let taken = state.take();
    assert_eq!(commanded(&taken), [false, true, true]);
    assert_eq!((taken.difference(), taken.difference_upper(), taken.brightness()), (0.0, 0.25, 1.0));
    assert_eq!(commanded(&state), [false; 3]);
    assert_eq!(state.brightness(), 1.0);
}

#[test]
fn sliders_opposing_steps_are_commands_and_missing_columns_are_not() {
    let l = SlidersLayout::new(Placement::Linear, Frames::Incremental, 10).unwrap();
    let mut state = SlidersState::try_new(0.0, 0.0, 0.75, 1.0).unwrap();
    let mut scratch = vec![Column::default(); 6];
    l.decode(voxels(&[(2, 0), (3, 0)]).iter(), &mut scratch, &mut state).unwrap();
    assert_eq!(commanded(&state), [false, true, false]);
    assert_eq!(state.brightness(), 0.75);
    // Past both ends
    l.decode(voxels(&[(1, 0), (4, 0)]).iter(), &mut scratch, &mut state).unwrap();
    assert_eq!(commanded(&state), [true; 3]);
    assert_eq!((state.difference(), state.difference_upper(), state.contrast()), (0.0, 1.0, 1.0));
}

#[test]
fn sliders_refuse_values_outside_their_range() {
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.001, 1.001] {
        for place in 0..4u8 {
            let mut values = [0.5; 4];
            values[usize::from(place)] = bad;
            let [difference, upper, brightness, contrast] = values;
            assert_eq!(
                SlidersState::try_new(difference, upper, brightness, contrast),
                Err(CoderError::ValueOutOfRange { value: place }),
                "{bad}"
            );
        }
    }
    assert!(SlidersState::try_new(0.0, 1.0, 0.0, 1.0).is_ok());
}

//endregion

//region Pointers

struct PointerRun {
    scratch: Vec<Column>,
    states: Vec<PointerState>,
    changed: Vec<bool>,
}

impl PointerRun {
    fn new(l: &PointerLayout) -> Self {
        let n = l.channels().get() as usize;
        Self {
            scratch: vec![Column::default(); l.scratch_columns()],
            states: vec![PointerState::default(); n],
            changed: vec![false; n],
        }
    }

    fn decode(&mut self, l: &PointerLayout, list: &[(u32, u32)]) {
        l.decode(voxels(list).iter(), &mut self.scratch, &mut self.states, &mut self.changed)
            .unwrap();
    }
}

fn pointer(kind: PointerKind, form: PointerForm, placement: Placement, depth: u32) -> PointerLayout {
    PointerLayout::new(channels(2), kind, form, placement, depth).unwrap()
}

#[test]
fn spatial_absolute_needs_all_three_axes() {
    let l = pointer(PointerKind::Spatial, PointerForm::Absolute, Placement::Linear, 10);
    let mut run = PointerRun::new(&l);
    assert_eq!(run.states[0].values(), [0.0, 0.0, 0.0]);
    run.decode(&l, &[(0, 0), (1, 9)]);
    assert_eq!(run.changed, [false, false]);
    run.decode(&l, &[(0, 0), (1, 9), (2, 4)]);
    assert_eq!(run.states[0].values(), [1.0, 0.0, 1.0 - 4.0f32 / (9.0 * 1.0)]);
    assert_eq!(run.changed, [true, false]);
    // channel 1 sits at columns 3 to 5; channel 0 keeps its last place when it is silent
    run.decode(&l, &[(3, 9), (4, 9), (5, 0)]);
    assert_eq!(run.states[1].values(), [0.0, 0.0, 1.0]);
    assert_eq!(run.states[0].values(), [1.0, 0.0, 1.0 - 4.0f32 / (9.0 * 1.0)]);
}

#[test]
fn spatial_one_column_form_fills_the_other_axes_with_zero() {
    let l = pointer(PointerKind::Spatial, PointerForm::AbsoluteOneColumn, Placement::Linear, 10);
    let mut run = PointerRun::new(&l);
    run.decode(&l, &[(1, 0)]);
    assert_eq!(run.states[1].values(), [1.0, 0.0, 0.0]);
    assert_eq!(run.changed, [false, true]);
}

#[test]
fn angular_one_column_form_never_gives_a_value() {
    let l = pointer(PointerKind::Angular, PointerForm::AbsoluteOneColumn, Placement::Linear, 10);
    let mut run = PointerRun::new(&l);
    run.decode(&l, &[(0, 0), (1, 0)]);
    assert_eq!(run.changed, [false, false]);
    assert_eq!(run.states[0].values(), [0.0, 0.0, 0.0]);
}

#[test]
fn incremental_pointer_pushes_up_less_down_and_silent_axes_read_zero() {
    for kind in [PointerKind::Spatial, PointerKind::Angular] {
        let l = pointer(kind, PointerForm::Incremental, Placement::Linear, 10);
        let mut run = PointerRun::new(&l);
        // x up z0, y down z0 and y up z0 (cancel), z silent
        run.decode(&l, &[(0, 0), (2, 0), (3, 0)]);
        assert_eq!(run.states[0].values(), [1.0, 0.0, 0.0]);
        // next burst only z down: x goes back to 0, it does not keep its last value
        run.decode(&l, &[(5, 0)]);
        assert_eq!(run.states[0].values(), [0.0, 0.0, -1.0]);
        // silence keeps the last push
        run.decode(&l, &[]);
        assert_eq!(run.states[0].values(), [0.0, 0.0, -1.0]);
        // channel 1 starts at column 6
        run.decode(&l, &[(6, 0)]);
        assert_eq!(run.states[1].values(), [1.0, 0.0, 0.0]);
    }
}

#[test]
fn angular_absolute_reads_angles_from_minus_one_to_one() {
    let l = pointer(PointerKind::Angular, PointerForm::Absolute, Placement::Linear, 10);
    let mut run = PointerRun::new(&l);
    // 1 - 2 * (z / 9)
    run.decode(&l, &[(0, 0), (1, 9), (2, 4)]);
    assert_eq!(run.states[0].values(), [1.0, -1.0, 1.0 - 2.0 * (4.0f32 / 9.0)]);
    let f = pointer(PointerKind::Angular, PointerForm::Absolute, Placement::Fractional, 8);
    let mut run = PointerRun::new(&f);
    // sums 0.5, 0.25 and 0.125 map to 2s - 1
    run.decode(&f, &[(0, 0), (1, 1), (2, 2)]);
    assert_eq!(run.states[0].values(), [0.0, -0.5, -0.75]);
}

#[test]
fn pointers_at_depth_one() {
    let spatial = pointer(PointerKind::Spatial, PointerForm::Absolute, Placement::Linear, 1);
    let mut run = PointerRun::new(&spatial);
    run.decode(&spatial, &[(0, 0), (1, 0), (2, 0)]);
    assert_eq!(run.states[0].values(), [1.0, 1.0, 1.0]);
    let angular = pointer(PointerKind::Angular, PointerForm::Absolute, Placement::Linear, 1);
    let mut run = PointerRun::new(&angular);
    run.decode(&angular, &[(0, 0), (1, 0), (2, 0)]);
    assert_eq!(run.states[0].values(), [0.0, 0.0, 0.0]);
    assert_eq!(run.changed, [true, false]);
}

#[test]
fn pointer_layouts_are_checked_and_buffers_too() {
    assert_eq!(
        PointerLayout::new(channels(1), PointerKind::Spatial, PointerForm::Absolute, Placement::Linear, 0),
        Err(CoderError::NoDepth)
    );
    let l = pointer(PointerKind::Spatial, PointerForm::Absolute, Placement::Linear, 4);
    let mut short = vec![Column::default(); 5];
    let mut states = vec![PointerState::default(); 2];
    let mut changed = vec![false; 2];
    let none: Vec<Voxel> = Vec::new();
    assert_eq!(
        l.decode(none.iter(), &mut short, &mut states, &mut changed),
        Err(CoderError::BufferTooSmall { needed: 6 })
    );
}

//endregion

//region Strength

/// Only a strength of exactly 0 is skipped: negative and not-a-number strengths count as firing,
/// and the strength is never a weight.
#[test]
fn only_a_strength_of_exactly_zero_is_silent() {
    let l = pointer(PointerKind::Spatial, PointerForm::AbsoluteOneColumn, Placement::Linear, 10);
    for strength in [-1.0, f32::NAN, 0.001, 255.0] {
        let mut run = PointerRun::new(&l);
        l.decode(
            [Voxel::new(0, 0, 0, strength)].iter(),
            &mut run.scratch,
            &mut run.states,
            &mut run.changed,
        )
        .unwrap();
        assert_eq!(run.states[0].values(), [1.0, 0.0, 0.0], "strength {strength}");
    }
    let mut run = PointerRun::new(&l);
    l.decode(
        [Voxel::new(0, 0, 0, 0.0), Voxel::new(0, 0, 0, -0.0)].iter(),
        &mut run.scratch,
        &mut run.states,
        &mut run.changed,
    )
    .unwrap();
    assert_eq!(run.changed, [false, false]);
}

//endregion
