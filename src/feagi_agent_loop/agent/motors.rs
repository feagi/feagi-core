//! The motor side of [`FeagiAgent`]: decoding what fired and reading the values

use super::state::AgentState;
use super::{FeagiAgent, FeagiAgentError, UnitState, ValueShape};
use crate::feagi_agent_loop::frames::FrameAreas;
use crate::feagi_agent_loop::motor_gate::{Command, MotorGateError, Slot, SpeedLimit};
use core::num::NonZeroUsize;
use core::time::Duration;
use crate::feagi_io_units::coders::servo::DEFAULT_STEP;
use crate::feagi_io_units::{GazeCommands, GazeState, GridLayout, Joint, MidiControl, MidiControls, MidiLayout, PercentageLayout, PointerState, ServoState, SlidersState, SpectrumColumn, Voxel};
use std::time::Instant;

/// Long enough for a program that fires a speed every few bursts, short enough that a motor doesn't run far
const DEFAULT_STOP_TIME: Duration = Duration::from_millis(500);
/// A shorter time would stop a motor between two commands of an ordinary brain
const SHORTEST_STOP_TIME: Duration = Duration::from_millis(200);
/// A longer time lets a motor run too far after its last command
const LONGEST_STOP_TIME: Duration = Duration::from_secs(2);
/// So that a brain that fires a speed every few bursts doesn't stutter, also a slow one
const LEAST_BURSTS_TO_STOP: u32 = 4;
/// So that a firing seen one motor frame late, or one late frame, doesn't stop the motor
const LEAST_MOTOR_FRAMES_TO_STOP: f32 = 3.0;

pub(super) struct MotorArea {
    pub(super) size: [u32; 3],
    pub(super) number: Option<u16>,
    /// Of the last burst
    pub(super) voxels: Vec<Voxel>,
}

pub(super) struct PercentageMotor {
    pub(super) layout: PercentageLayout,
    pub(super) values: Vec<f32>,
}

/// A rotary motor that takes speeds reads 0 once its channel hasn't fired for a while
pub(super) struct RotaryStop {
    /// As the program set it
    time: Duration,
    /// When each channel last fired, in the loop's time. None once it reads 0
    fired_at: Vec<Option<Duration>>,
    /// Which channels fired in the burst being read
    fired: Vec<bool>,
}

impl RotaryStop {
    pub(super) fn new(channels: usize) -> Self {
        Self {
            time: DEFAULT_STOP_TIME,
            fired_at: vec![None; channels],
            fired: vec![false; channels],
        }
    }
}

pub(super) struct GridMotor {
    pub(super) layout: GridLayout,
    pub(super) values: Vec<f32>,
}

impl AgentState {
    pub(super) fn servo_speed(&self, unit: usize, channel: u16) -> Option<f32> {
        let UnitState::Servo { states, .. } = self.units.get(unit)? else {
            return None;
        };
        // The coder gives full speed while the area never fired, which the brain didn't ask for
        states
            .get(usize::from(channel))
            .filter(|state| state.speed_was_set())
            .map(ServoState::speed)
    }
}

impl UnitState {
    /// Back to what a motor holds before its first burst. A silent area keeps what it gave last, which must not be
    /// taken for a value of a new connection
    pub(super) fn forget_values(&mut self) {
        match self {
            Self::Sensor { .. } => {}
            Self::Percentages { motors, changed, stop, .. } => {
                motors.iter_mut().for_each(|motor| motor.values.fill(0.0));
                changed.fill(false);
                if let Some(stop) = stop {
                    stop.fired_at.fill(None);
                }
            }
            Self::Grids { motors, changed, .. } => {
                motors.iter_mut().for_each(|motor| motor.values.fill(0.0));
                changed.fill(false);
            }
            Self::Pictures { bytes, changed, .. } => {
                bytes.fill(0);
                changed.fill(false);
            }
            Self::Spectra { columns, changed, .. } => {
                columns.fill(SpectrumColumn::default());
                changed.fill(false);
            }
            Self::Poses {
                joints, commanded, changed, ..
            } => {
                joints.fill(None);
                commanded.fill(false);
                changed.fill(false);
            }
            Self::Switches { on, commanded, changed, .. } => {
                on.fill(false);
                commanded.fill(false);
                changed.fill(false);
            }
            Self::Servo { states, fired, changed, .. } => {
                states.fill(ServoState::new());
                fired.fill(false);
                changed.fill(false);
            }
            Self::Pointer { states, fired, changed, .. } => {
                states.fill(PointerState::default());
                fired.fill(false);
                changed.fill(false);
            }
            Self::Gaze { states, .. } => states.fill(GazeState::new()),
            Self::Sliders { start, state, .. } => *state = *start,
            Self::Midi { notes, controls, .. } => {
                notes.fill(0.0);
                controls.fill(None);
            }
        }
    }

    /// Sets a channel to 0 that hasn't fired for its time, or `least` if that is longer.
    /// That is no command, so `changed` isn't set
    pub(super) fn stop_rotary_motors(&mut self, now: Duration, least: Duration) {
        let Self::Percentages {
            motors,
            changed,
            stop: Some(stop),
            ..
        } = self
        else {
            return;
        };
        let time = stop.time.max(least);
        for (channel, (fired_at, flag)) in stop.fired_at.iter_mut().zip(changed.iter_mut()).enumerate() {
            if fired_at.is_some_and(|at| now >= at.saturating_add(time)) {
                *fired_at = None;
                *flag = false;
                for motor in motors.iter_mut() {
                    let per_channel = NonZeroUsize::new(motor.values.len() / stop.fired.len()).map_or(1, NonZeroUsize::get);
                    motor
                        .values
                        .chunks_mut(per_channel)
                        .nth(channel)
                        .into_iter()
                        .flatten()
                        .for_each(|value| *value = 0.0);
                }
            }
        }
    }

    /// A sound or a note must not go on while nothing new comes. A picture stays, and so do the controls of an instrument
    pub(super) fn silence(&mut self) {
        match self {
            Self::Spectra { columns, changed, .. } => {
                columns.fill(SpectrumColumn::default());
                changed.fill(true);
            }
            Self::Midi { .. } => self.release_notes(),
            _ => {}
        }
    }

    pub(super) fn release_notes(&mut self) {
        if let Self::Midi { notes, .. } = self {
            notes.fill(0.0);
        }
    }

    /// A held pedal keeps released notes sounding, so it goes up with them when the brain is lost
    pub(super) fn release_pedal(&mut self) {
        if let Self::Midi { controls, .. } = self {
            controls.iter_mut().skip(MidiControl::Sustain as usize).step_by(MidiControl::COUNT).for_each(|level| *level = None);
        }
    }

    /// The brain said that it paused, so an instrument forgets its controls. Lost frames are no pause
    pub(super) fn reset_controls(&mut self) {
        if let Self::Midi { controls, .. } = self {
            controls.fill(None);
        }
    }

    /// Sliders keep their values, and forget which of them were commanded
    pub(super) fn forget_commands(&mut self) {
        if let Self::Sliders { state, .. } = self {
            state.take();
        }
    }

    /// Takes over what fired in a burst, which ran at `at` of the loop's time. An area that isn't in the frame was
    /// silent. `changed` adds up over the bursts of one frame, from `is_first` on
    pub(super) fn read_burst(&mut self, frame: FrameAreas<'_>, is_first: bool, at: Duration) {
        let read_voxels = |areas: &mut Vec<MotorArea>| {
            for area in areas {
                area.voxels.clear();
                if let Some(in_frame) = frame.clone().find(|in_frame| Some(in_frame.number) == area.number) {
                    area.voxels.extend(in_frame.voxels_in(area.size));
                }
            }
        };
        match self {
            Self::Sensor { .. } => {}
            Self::Percentages {
                areas,
                motors,
                changed,
                scratch,
                stop,
                ..
            } => {
                read_voxels(areas);
                if is_first {
                    changed.fill(false);
                }
                // A rotary motor needs to know what fired in this burst alone
                let marks = match stop {
                    Some(stop) => {
                        stop.fired.fill(false);
                        &mut stop.fired
                    }
                    None => &mut *changed,
                };
                for (area, motor) in areas.iter().zip(motors) {
                    motor
                        .layout
                        .decode(area.voxels.iter(), scratch, &mut motor.values, marks)
                        .expect("the buffers were made for this layout");
                }
                if let Some(stop) = stop {
                    for ((fired, fired_at), flag) in stop.fired.iter().zip(&mut stop.fired_at).zip(changed) {
                        if *fired {
                            // Never backwards, also when a slower brain makes a repeat look older
                            *fired_at = (*fired_at).max(Some(at));
                            *flag = true;
                        }
                    }
                }
            }
            Self::Grids { areas, motors, changed, .. } => {
                read_voxels(areas);
                // A grid is only cleared before its new values while its flag is not set
                let before = (!is_first).then(|| changed.clone());
                changed.fill(false);
                for (area, motor) in areas.iter().zip(motors) {
                    motor
                        .layout
                        .decode(area.voxels.iter(), &mut motor.values, changed)
                        .expect("the buffers were made for this layout");
                }
                for (flag, was) in changed.iter_mut().zip(before.into_iter().flatten()) {
                    *flag |= was;
                }
            }
            Self::Pictures {
                areas,
                layout,
                bytes,
                changed,
            } => {
                read_voxels(areas);
                // A picture is only cleared before its new pixels while its flag is not set
                let before = (!is_first).then(|| changed.clone());
                changed.fill(false);
                let voxels = areas.first().map_or(&[][..], |area| &area.voxels).iter();
                layout.decode(voxels, bytes, changed).expect("the buffers were made for this layout");
                for (flag, was) in changed.iter_mut().zip(before.into_iter().flatten()) {
                    *flag |= was;
                }
            }
            // Each burst takes the place of the one before, a silent one too
            Self::Spectra {
                areas,
                layout,
                columns,
                changed,
            } => {
                read_voxels(areas);
                let voxels = areas.first().map_or(&[][..], |area| &area.voxels).iter();
                layout.decode(voxels, columns, changed).expect("the buffers were made for this layout");
            }
            Self::Poses {
                areas,
                layout,
                joints,
                scratch,
                commanded,
                changed,
            } => {
                read_voxels(areas);
                if is_first {
                    changed.fill(false);
                }
                let voxels = areas.first().map_or(&[][..], |area| &area.voxels).iter();
                layout
                    .decode(voxels, scratch, joints, changed)
                    .expect("the buffers were made for this layout");
                let per_channel = joints.chunks(layout.scratch_joints());
                for ((flag, was), of_channel) in changed.iter_mut().zip(commanded).zip(per_channel) {
                    *was |= of_channel.iter().any(Option::is_some);
                    *flag &= *was;
                }
            }
            // A level: each burst takes the place of the one before, and silence is off
            Self::Switches {
                areas,
                layout,
                on,
                commanded,
                changed,
            } => {
                read_voxels(areas);
                let voxels = areas.first().map_or(&[][..], |area| &area.voxels).iter();
                layout.decode(voxels, on, changed).expect("the buffers were made for this layout");
                for ((flag, was), is_on) in changed.iter_mut().zip(commanded).zip(on.iter()) {
                    *was |= *is_on;
                    *flag &= *was;
                }
            }
            Self::Servo {
                areas,
                layout,
                states,
                fired,
                changed,
                scratch,
            } => {
                read_voxels(areas);
                if is_first {
                    changed.fill(false);
                }
                fired.fill(false);
                let voxels = |area: usize| areas.get(area).map_or(&[][..], |area| &area.voxels).iter();
                layout
                    .decode(voxels(0), voxels(1), voxels(2), scratch, states, fired)
                    .expect("the buffers were made for this layout");
                for ((flag, now), state) in changed.iter_mut().zip(fired).zip(states.iter()) {
                    // Pushes that cancel out ask for nothing
                    let cancelled = state.incremental_fired() && state.step() == 0.0;
                    *flag |= *now && !(cancelled && !state.absolute_fired() && !state.speed_fired());
                }
            }
            Self::Pointer {
                areas,
                layout,
                states,
                fired,
                changed,
                scratch,
                in_steps,
                ..
            } => {
                read_voxels(areas);
                if is_first {
                    changed.fill(false);
                }
                fired.fill(false);
                let voxels = areas.first().map_or(&[][..], |area| &area.voxels).iter();
                layout
                    .decode(voxels, scratch, states, fired)
                    .expect("the buffers were made for this layout");
                for ((flag, now), state) in changed.iter_mut().zip(fired).zip(states.iter()) {
                    // Pushes that cancel out on every axis ask for nothing
                    *now &= !*in_steps || state.values() != [0.0; 3];
                    *flag |= *now;
                }
            }
            Self::Gaze {
                areas,
                layout,
                states,
                changed,
                scratch,
            } => {
                read_voxels(areas);
                let voxels = |area: usize| areas.get(area).map_or(&[][..], |area| &area.voxels).iter();
                layout
                    .decode(voxels(0), voxels(1), scratch, states, changed)
                    .expect("the buffers were made for this layout");
            }
            Self::Sliders {
                areas,
                layout,
                state,
                scratch,
                ..
            } => {
                read_voxels(areas);
                for area in areas {
                    layout
                        .decode(area.voxels.iter(), scratch, state)
                        .expect("the buffers were made for this layout");
                }
            }
            Self::Midi {
                areas,
                layout,
                notes,
                controls,
                scratch,
                changed,
            } => {
                read_voxels(areas);
                let voxels = |area: usize| areas.get(area).map_or(&[][..], |area| &area.voxels).iter();
                layout
                    .decode(voxels(0), voxels(1), notes, controls, scratch, changed)
                    .expect("the buffers were made for this layout");
            }
        }
    }
}

/// One channel's part of the values of all channels
pub(super) fn midi_channel<'a>(
    layout: &MidiLayout,
    notes: &'a [f32],
    controls: &'a [Option<f32>],
    channel: u16,
) -> Option<(&'a [f32], &'a MidiControls)> {
    let notes = notes.chunks_exact(layout.notes() as usize).nth(usize::from(channel))?;
    let controls = controls.get(usize::from(channel) * MidiControl::COUNT..)?.first_chunk()?;
    Some((notes, controls))
}

impl FeagiAgent {
    //region Motors

    /// What an area of a motor gives. All areas of a servo have the servo's shape
    pub fn motor_shape(&self, unit: usize, area: usize) -> Option<ValueShape> {
        match self.state.units.get(unit)? {
            UnitState::Percentages { motors, .. } => Some(ValueShape::of(&motors.get(area)?.layout)),
            UnitState::Grids { motors, .. } => Some(ValueShape::of_grid(&motors.get(area)?.layout)),
            UnitState::Pictures { areas, layout, .. } => (area < areas.len()).then(|| ValueShape::of_picture(layout)),
            UnitState::Spectra { areas, layout, .. } => (area < areas.len()).then(|| ValueShape::of_spectrum(layout)),
            UnitState::Poses { areas, layout, .. } => (area < areas.len()).then(|| ValueShape::Pose {
                channels: layout.channels().get(),
                width: layout.width(),
                height: layout.height(),
                joints: layout.joints(),
            }),
            UnitState::Switches { areas, layout, .. } => (area < areas.len()).then(|| ValueShape::OnOff {
                channels: layout.channels().get(),
            }),
            UnitState::Servo { areas, layout, .. } => (area < areas.len()).then(|| ValueShape::Servo {
                channels: layout.channels().get(),
            }),
            UnitState::Pointer { areas, layout, .. } => (area < areas.len()).then(|| ValueShape::Pointer {
                channels: layout.channels().get(),
            }),
            UnitState::Midi { layout, .. } => ValueShape::of_midi(layout).get(area).copied(),
            UnitState::Sensor { .. } | UnitState::Gaze { .. } | UnitState::Sliders { .. } => None,
        }
    }

    /// How many areas a unit has
    pub fn area_count(&self, unit: usize) -> Option<usize> {
        Some(match self.state.units.get(unit)? {
            UnitState::Sensor { areas, .. } => areas.len(),
            UnitState::Percentages { areas, .. }
            | UnitState::Grids { areas, .. }
            | UnitState::Pictures { areas, .. }
            | UnitState::Switches { areas, .. }
            | UnitState::Poses { areas, .. }
            | UnitState::Spectra { areas, .. }
            | UnitState::Servo { areas, .. }
            | UnitState::Pointer { areas, .. }
            | UnitState::Gaze { areas, .. }
            | UnitState::Sliders { areas, .. }
            | UnitState::Midi { areas, .. } => areas.len(),
        })
    }

    /// A unit that may give something: not one that can move something while the brain may not move the body
    fn open_unit(&self, unit: usize) -> Option<&UnitState> {
        let found = self.state.units.get(unit)?;
        let is_open = match self.state.shown {
            // Nothing is shown of before a pause or a lost brain
            Some(has_new) => has_new,
            None => !found.is_movable() || self.may_move(),
        };
        is_open.then_some(found)
    }

    /// The values of all channels of an area, if the unit is a motor other than a servo or pointer and doesn't move in steps.
    /// An agent can't read a motor that moves in steps yet.
    /// While the brain is silent they stay those of the last burst (with a stop timer, None): while
    /// [`Self::is_connected`] is false keep the output in its safe state, whatever this gives.
    /// An agent of [`Self::display_only`] gives None then, and after a pause or a stall.
    ///
    /// A rotary motor that takes speeds reads 0 after its stop time, see [`Self::set_rotary_stop_time`]. Call
    /// [`Self::next_event`] at least every 50 ms and read it after every return, also when nothing happened.
    /// No value means stop at once. Ramping and holding or braking is the controller's job.
    /// A body that can fall needs its own fallback. The brain should fire at least every 3rd burst
    pub fn motor_values(&self, unit: usize, area: usize) -> Option<&[f32]> {
        match self.open_unit(unit)? {
            UnitState::Percentages { motors, in_steps: false, .. } => Some(&motors.get(area)?.values),
            UnitState::Grids { motors, .. } => Some(&motors.get(area)?.values),
            _ => None,
        }
    }

    /// The pictures of all channels of a picture motor: one byte per colour, rows from the top, then columns, then
    /// colours, one channel after the other. A channel keeps its picture until the brain gives it a new one
    pub fn motor_picture(&self, unit: usize, area: usize) -> Option<&[u8]> {
        match self.open_unit(unit)? {
            UnitState::Pictures { areas, bytes, .. } if area < areas.len() => Some(bytes),
            _ => None,
        }
    }

    /// The sound spectra of all channels of an audio motor, one channel after the other. They are those of the last
    /// burst, so a silent one gives silence, as does a pause or a lost link
    pub fn motor_spectrum(&self, unit: usize, area: usize) -> Option<&[SpectrumColumn]> {
        match self.open_unit(unit)? {
            UnitState::Spectra { areas, columns, .. } if area < areas.len() => Some(columns),
            _ => None,
        }
    }

    /// The joints of a channel of a pose motor. A joint that is None must not be moved, and neither may any joint while
    /// the whole answer is None: until the brain gives the channel a joint, during a pause, after a new connection and without
    /// permission. No speed limit holds the joints back. Without a stop timer a silent brain leaves the joints as they are.
    /// An agent of [`Self::display_only`] needs no permission, and shows nothing of before a pause, a loss or a stall
    pub fn read_pose(&self, unit: usize, channel: u16) -> Option<&[Option<Joint>]> {
        match self.open_unit(unit)? {
            UnitState::Poses {
                layout, joints, commanded, ..
            } if *commanded.get(usize::from(channel))? => joints.chunks(layout.scratch_joints()).nth(usize::from(channel)),
            _ => None,
        }
    }

    /// If a channel of an on/off output is on, as of the last burst. None (until the brain first turns it on, during a
    /// pause, after a new connection and without permission) means the program must put its output into its safe state, not
    /// leave it as it is. While [`Self::is_connected`] is false keep the output in its safe state, whatever this gives
    pub fn read_on(&self, unit: usize, channel: u16) -> Option<bool> {
        match self.open_unit(unit)? {
            UnitState::Switches { on, commanded, .. } if *commanded.get(usize::from(channel))? => on.get(usize::from(channel)).copied(),
            _ => None,
        }
    }

    /// The notes and controls of one channel of a MIDI output after the last burst: a strength of 0 to 1 per note, 0 when
    /// silent, and None for a control that didn't fire, which means pedal up, pitch bend centred and no modulation.
    /// None for volume says nothing, so keep the last volume.
    /// MIDI needs no permission to move: don't drive with it what can move or hurt someone. Notes are released when
    /// values are dropped. A motor rate leaves bursts out, and a short note with them, so set none for an instrument.
    /// [`Self::disconnect`] releases nothing: the program has to
    /// A pause releases the notes and sets the controls to None. A lost brain releases the notes and the sustain pedal, and keeps the other controls
    pub fn motor_midi(&self, unit: usize, channel: u16) -> Option<(&[f32], &MidiControls)> {
        let UnitState::Midi { layout, notes, controls, .. } = self.open_unit(unit)? else {
            return None;
        };
        midi_channel(layout, notes, controls, channel)
    }

    // The calls below are temporary, as is `crate::feagi_agent_loop::motor_gate`: pipeline stages will replace them

    /// The servo's position to move to, at most as fast as its [`SpeedLimit`] allows. None until its position is given and the brain
    /// then commands it, and again after a pause, a silent brain or a lost permission. A new connection, or with a stop timer a
    /// silent brain, clears the position too.
    ///
    /// Moves also end when the program didn't look (`next_event`) for 0.45 s. After any of these a servo that was ever
    /// reported goes on from its newest report if that is younger than 0.45 s, and else waits for a new one. So go on
    /// reporting it, also in a pause. Report before the first `send`, `allow_motion` or `next_event` of a pass, and again
    /// before you read. In a loop slower than 0.45 s with a fast brain the waiting data frames can all be old: call
    /// `next_event` twice before reading, or set a lower motor rate.
    /// One that never reported goes on from its last value only with [`SpeedLimit::Cautious`] and
    /// [`SpeedLimit::TopSpeed`]: it has to keep its power and must not be moved by hand. With
    /// [`SpeedLimit::ByController`] a commanded servo always needs a new report or start position, so without reports also
    /// after a pause or 0.45 s without a look. After `Lost`, its known position is the last value given.
    ///
    /// While it is held as stuck, the position its joint was found at. A limited servo moves slower when it is read fewer than 20 times a
    /// second. A full push moves the described step size (0.002 of the range without one), and a speed limit cuts larger steps.
    /// A changed limit forgets the position: report it again, also if unchanged.
    /// While steps are followed, a report can change the value without a new command: don't take that for one
    pub fn read_servo(&mut self, unit: usize, channel: u16) -> Option<f32> {
        self.open_unit(unit)?;
        let slot = self.servo_slot(unit, channel)?;
        self.state.read_gate(slot, Instant::now())
    }

    /// The speed the brain's speed area asks of the servo, 0 to 1, where 0 is to stand still. None until that area fires, and while
    /// the brain may not move the body. Kept until a new connection. The program applies it: [`Self::read_servo`] doesn't
    pub fn read_servo_speed(&self, unit: usize, channel: u16) -> Option<f32> {
        self.open_unit(unit)?;
        self.state.servo_speed(unit, channel)
    }

    /// Where the servo is, at any time, also in a pause: see [`crate::feagi_agent_loop::motor_gate::MotorGate::report_position`]. With
    /// [`SpeedLimit::ByController`] a wrong report makes the joint jump: leave out failed reads and implausible values,
    /// and never let a position wrap from 1 to 0
    pub fn report_position(&mut self, unit: usize, channel: u16, position: f32) -> Result<(), MotorGateError> {
        let slot = self.servo_slot(unit, channel).ok_or(MotorGateError::NoSuchMotor)?;
        self.state.link.gate.report_position(slot, position, self.state.time(Instant::now()))
    }

    /// See [`crate::feagi_agent_loop::motor_gate::MotorGate::set_start_position`]: a wrong position makes the servo jump
    pub fn set_start_position(&mut self, unit: usize, channel: u16, position: f32) -> Result<(), MotorGateError> {
        let slot = self.servo_slot(unit, channel).ok_or(MotorGateError::NoSuchMotor)?;
        self.state.link.gate.set_start_position(slot, position)
    }

    /// See [`crate::feagi_agent_loop::motor_gate::MotorGate::set_speed_limit`]: a new limit ends the servo's move and forgets its position
    pub fn set_speed_limit(&mut self, unit: usize, channel: u16, limit: SpeedLimit) -> Result<(), MotorGateError> {
        let slot = self.servo_slot(unit, channel).ok_or(MotorGateError::NoSuchMotor)?;
        self.state.link.gate.set_speed_limit(slot, limit)
    }

    /// Where axis 0, 1 or 2 of a pointer is to move to: 0 to 1, or -1 to 1 for angles. As [`Self::read_servo`], but None
    /// until the brain commands an axis whose position is known, also after a pause or a lost permission or link, or 0.45 s
    /// without a `next_event`.
    /// A full push moves an axis 0.002 of its range, and a speed limit cuts larger steps
    pub fn read_pointer(&mut self, unit: usize, channel: u16, axis: u8) -> Option<f32> {
        self.state.read_pointer(unit, channel, axis, Instant::now())
    }

    /// Where the axis of a pointer is, at any time, in the range of [`Self::read_pointer`]. As [`Self::report_position`]: after
    /// a pause, a lost brain or a late `next_event`, an axis that was ever reported needs a report younger than 0.45 s
    pub fn report_pointer_position(&mut self, unit: usize, channel: u16, axis: u8, position: f32) -> Result<(), MotorGateError> {
        self.state.report_pointer_position(unit, channel, axis, position, Instant::now())
    }

    /// As [`Self::set_start_position`]. The axis still gives nothing until the brain commands it
    pub fn set_pointer_start_position(&mut self, unit: usize, channel: u16, axis: u8, position: f32) -> Result<(), MotorGateError> {
        let (slot, lowest) = self.state.pointer_slot(unit, channel, axis).ok_or(MotorGateError::NoSuchPointerAxis)?;
        let refused = |_| MotorGateError::NotAPointerPosition { lowest };
        self.state.link.gate.set_start_position(slot, to_gate(position, lowest)).map_err(refused)
    }

    /// As [`Self::set_speed_limit`], for an axis of a pointer
    pub fn set_pointer_speed_limit(&mut self, unit: usize, channel: u16, axis: u8, limit: SpeedLimit) -> Result<(), MotorGateError> {
        let (slot, _) = self.state.pointer_slot(unit, channel, axis).ok_or(MotorGateError::NoSuchPointerAxis)?;
        self.state.link.gate.set_speed_limit(slot, limit)
    }

    /// How long a rotary motor that takes speeds keeps a speed after its channel last fired: 0.2 to 2 seconds, 0.5 if
    /// not set. Then it reads 0. At slow brains or low motor rates it is longer: at least 4 bursts and 3 motor frames.
    /// A program that hangs stops nothing, so a real motor needs its own command timeout
    pub fn set_rotary_stop_time(&mut self, unit: usize, time: Duration) -> Result<(), FeagiAgentError> {
        self.state.set_rotary_stop_time(unit, time)
    }

    fn servo_slot(&self, unit: usize, channel: u16) -> Option<usize> {
        match self.state.units.get(unit)? {
            UnitState::Servo { states, .. } if usize::from(channel) < states.len() => {
                Some(self.state.motor_slots.get(unit)?.first()? + usize::from(channel))
            }
            _ => None,
        }
    }

    /// Which channels of a motor got something in the last burst. While the brain is silent it stays that of the last
    /// burst, until a new connection. A rotary motor's stop to 0 isn't marked, see [`Self::set_rotary_stop_time`]
    pub fn changed_channels(&self, unit: usize) -> Option<&[bool]> {
        match self.open_unit(unit)? {
            UnitState::Percentages { changed, .. }
            | UnitState::Grids { changed, .. }
            | UnitState::Pictures { changed, .. }
            | UnitState::Switches { changed, .. }
            | UnitState::Poses { changed, .. }
            | UnitState::Spectra { changed, .. }
            | UnitState::Servo { changed, .. }
            | UnitState::Pointer { changed, .. } => Some(changed),
            UnitState::Sensor { .. } | UnitState::Gaze { .. } | UnitState::Sliders { .. } => None,
            // The MIDI coder flags every channel in every burst, which says nothing
            UnitState::Midi { .. } => None,
        }
    }

    /// What one channel was commanded since the last take. A later frame may bring a missed command of the same permission,
    /// none from before it. None without permission, a gaze or the channel
    pub fn take_gaze(&mut self, unit: usize, channel: u16) -> Option<GazeCommands> {
        self.open_unit(unit)?;
        let UnitState::Gaze { states, .. } = self.state.units.get_mut(unit)? else {
            return None;
        };
        Some(states.get_mut(usize::from(channel))?.take_commands())
    }

    /// The sliders of a unit and which got a command since the last take: apply only those, missed bursts aren't replayed.
    /// None while the brain is lost, and for another kind of unit
    pub fn take_sliders(&mut self, unit: usize) -> Option<SlidersState> {
        if !self.state.link.is_connected() {
            return None;
        }
        match self.state.units.get_mut(unit)? {
            UnitState::Sliders { state, .. } => Some(state.take()),
            _ => None,
        }
    }

    /// Where the sliders stand now and after every new registration, so that the brain's steps go on from there.
    /// Commands not yet taken are discarded. False, and nothing changes, for another kind of unit
    pub fn set_sliders_start(&mut self, unit: usize, mut at: SlidersState) -> bool {
        let Some(UnitState::Sliders { start, state, .. }) = self.state.units.get_mut(unit) else {
            return false;
        };
        at.take();
        (*start, *state) = (at, at);
        true
    }

    //endregion
}

/// The gate counts every range from 0 to 1
fn to_gate(value: f32, lowest: i8) -> f32 {
    (value - f32::from(lowest)) / (1.0 - f32::from(lowest))
}

impl AgentState {
    pub(super) fn set_rotary_stop_time(&mut self, unit: usize, time: Duration) -> Result<(), FeagiAgentError> {
        let Some(UnitState::Percentages { stop: Some(stop), .. }) = self.units.get_mut(unit) else {
            return Err(FeagiAgentError::NoSuchRotaryMotor);
        };
        if !(SHORTEST_STOP_TIME..=LONGEST_STOP_TIME).contains(&time) {
            return Err(FeagiAgentError::RotaryStopTimeRefused);
        }
        stop.time = time;
        Ok(())
    }

    /// Stops the rotary motors whose channels didn't fire for too long
    pub(super) fn stop_rotary_motors(&mut self, now: Duration) {
        let bursts = Duration::from_micros(u64::from(self.link.burst_period_us())).saturating_mul(LEAST_BURSTS_TO_STOP);
        let frames = self
            .motor_rate_hz
            .and_then(|rate| Duration::try_from_secs_f32(LEAST_MOTOR_FRAMES_TO_STOP / rate).ok())
            .unwrap_or_default();
        self.units.iter_mut().for_each(|unit| unit.stop_rotary_motors(now, bursts.max(frames)));
    }

    /// The slot of an axis of a pointer, and the low end of its range
    pub(super) fn pointer_slot(&self, unit: usize, channel: u16, axis: u8) -> Option<(usize, i8)> {
        match self.units.get(unit)? {
            UnitState::Pointer { states, lowest, .. } if usize::from(channel) < states.len() && axis < 3 => {
                let first = self.motor_slots.get(unit)?.first()?;
                Some((first + usize::from(channel) * 3 + usize::from(axis), *lowest))
            }
            _ => None,
        }
    }

    pub(super) fn report_pointer_position(&mut self, unit: usize, channel: u16, axis: u8, position: f32, now: Instant) -> Result<(), MotorGateError> {
        let (slot, lowest) = self.pointer_slot(unit, channel, axis).ok_or(MotorGateError::NoSuchPointerAxis)?;
        let refused = |_| MotorGateError::NotAPointerPosition { lowest };
        self.link
            .gate
            .report_position(slot, to_gate(position, lowest), self.time(now))
            .map_err(refused)
    }

    pub(super) fn read_pointer(&mut self, unit: usize, channel: u16, axis: u8, now: Instant) -> Option<f32> {
        if !self.may_move(now) {
            return None;
        }
        let (slot, lowest) = self.pointer_slot(unit, channel, axis)?;
        let value = self.read_gate(slot, now)?;
        Some(f32::from(lowest) + value * (1.0 - f32::from(lowest)))
    }

    /// Gives the gate what the burst just decoded
    pub(super) fn pass_gate(&mut self) {
        for (unit, areas) in self.units.iter().zip(&self.motor_slots) {
            match unit {
                UnitState::Servo { states, .. } => {
                    let Some(first) = areas.first() else { continue };
                    for (channel, state) in states.iter().enumerate() {
                        if state.absolute_fired() {
                            self.link.gate.add(first + channel, Command::Absolute(state.target()));
                        } else if state.incremental_fired() {
                            self.link.gate.add(first + channel, Command::Step(state.step()));
                        }
                    }
                }
                UnitState::Pointer {
                    states,
                    fired,
                    lowest,
                    in_steps,
                    ..
                } => {
                    let Some(first) = areas.first() else { continue };
                    let fired = states.iter().zip(fired).enumerate().filter(|(_, (_, fired))| **fired);
                    for (channel, (state, _)) in fired {
                        for (axis, value) in state.values().into_iter().enumerate() {
                            let command = if *in_steps {
                                Command::Step(value * DEFAULT_STEP)
                            } else {
                                Command::Absolute(to_gate(value, *lowest))
                            };
                            self.link.gate.add(first + channel * 3 + axis, command);
                        }
                    }
                }
                UnitState::Sensor { .. }
                | UnitState::Percentages { .. }
                | UnitState::Grids { .. }
                | UnitState::Pictures { .. }
                | UnitState::Switches { .. }
                | UnitState::Poses { .. }
                | UnitState::Spectra { .. }
                | UnitState::Gaze { .. }
                | UnitState::Sliders { .. }
                | UnitState::Midi { .. } => {}
            }
        }
    }
}

/// One slot per servo and per axis of a pointer, and where each unit's slots begin
pub(super) fn gate_slots(units: &[UnitState]) -> (Vec<Slot>, Vec<Vec<usize>>) {
    let mut slots = Vec::new();
    let mut starts = Vec::new();
    for unit in units {
        let mut add = |count: usize| {
            let start = slots.len();
            slots.extend((0..count).map(|_| Slot::new()));
            start
        };
        starts.push(match unit {
            UnitState::Servo { states, .. } => vec![add(states.len())],
            UnitState::Pointer { states, .. } => vec![add(states.len() * 3)],
            UnitState::Sensor { .. }
            | UnitState::Percentages { .. }
            | UnitState::Grids { .. }
            | UnitState::Pictures { .. }
            | UnitState::Switches { .. }
            | UnitState::Poses { .. }
            | UnitState::Spectra { .. }
            | UnitState::Gaze { .. }
            | UnitState::Sliders { .. }
            | UnitState::Midi { .. } => Vec::new(),
        });
    }
    (slots, starts)
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::{AgentEvent, FeagiAgentError, LostReason};
    use super::*;
    use crate::feagi_agent_loop::connection::Registered;
    use crate::feagi_agent_loop::frames::{place_of, BrainHeader, BrainState, FrameWriter, SensorNote};
    use crate::feagi_agent_loop::keys::{brain_frame_keys, sensor_key};
    use crate::feagi_agent_loop::registration::{test_uuid, AcceptedRegistration, FeagiAgentIdentifier, RegisteredArea};
    use crate::feagi_agent_loop::safe_stop::SafeStop;
    use core::net::{Ipv4Addr, SocketAddr};
    use core::time::Duration;
    use crate::feagi_interop::node::feagi_node_id::FeagiNodeID;
    use crate::feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
    use crate::feagi_io_units::{CorticalUnitSpawnRequest, Frames, MotorUnit, Unit, UnitCoder};

    const SIZE: [u32; 3] = [3, 1, 10];

    fn request() -> CorticalUnitSpawnRequest {
        CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::ImageEnhancements))
    }

    pub(in super::super) fn agent_of(request: CorticalUnitSpawnRequest) -> Result<FeagiAgent, FeagiAgentError> {
        let mut network = ZenohConfigurationBuilder::new();
        // Never opened. Port 0 leaves the choice to the system
        network.set_ws_server_bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)));
        FeagiAgent::new(
            network.build().unwrap(),
            test_uuid("one"),
            None::<FeagiAgentIdentifier>,
            &[request],
            SafeStop::LeftToController,
        )
    }

    /// Registers the areas of the one unit, in the order of their sizes
    fn register(agent: &mut FeagiAgent, sizes: &[[u32; 3]]) {
        let node = FeagiNodeID::new_random();
        let registration = AcceptedRegistration {
            units_apart: Default::default(),
            changed_sensors: Default::default(),
            skipped_kinds: 0,
            session: core::num::NonZeroU32::MIN,
            time_ms: 0,
            areas: (0..).zip(sizes).map(|(area, &size)| RegisteredArea { unit: 0, area, size }).collect(),
            stimulated_areas: Default::default(),
            has_death_signal: false,
            groups: Default::default(),
            changed_motors: Default::default(),
            deleted_units: 0,
        };
        let registered = Registered {
            sensor_key: sensor_key(node, node),
            brain_keys: brain_frame_keys(node, node),
            registration,
        };
        agent.state.registered(registered, Instant::now());
    }

    /// Hands the agent a burst, with the newest first: age, area and place of each voxel, those of an area together
    fn frame(
        agent: &mut FeagiAgent,
        state: BrainState,
        burst: u32,
        sensor_note: SensorNote,
        sizes: &[[u32; 3]],
        fired: &[(u8, u16, [u32; 3])],
        now: Instant,
    ) -> Option<AgentEvent> {
        let header = BrainHeader {
            state,
            session: 1,
            burst,
            sensor_note,
            refused: None,
            microseconds_between_bursts: 10_000,
            has_motor_values: true,
            time_ms: 0,
        };
        let mut buffer = [0; 256];
        let mut writer = FrameWriter::new_brain(&mut buffer, header).expect("room");
        let mut open = None;
        for (age, area, place) in fired {
            if open.replace((*age, *area)) != Some((*age, *area)) {
                writer.start_repeated_area(*area, *age).expect("room");
            }
            let size = sizes[usize::from(*area)];
            writer.write_voxel(place_of(*place, size).expect("in the area"), 1.0).expect("room");
        }
        let length = writer.finish().len();
        agent.state.on_frame(&buffer[..length], now, now)
    }

    /// A burst of the sliders: age and column of each voxel, at the highest value
    fn slide(agent: &mut FeagiAgent, state: BrainState, burst: u32, fired: &[(u8, u32)]) -> Option<AgentEvent> {
        let fired: Vec<_> = fired.iter().map(|&(age, x)| (age, 0, [x, 0, 0])).collect();
        frame(agent, state, burst, SensorNote::Nothing, &[SIZE], &fired, Instant::now())
    }

    /// Difference, brightness and contrast: their values and which were commanded
    fn take(agent: &mut FeagiAgent) -> ([f32; 3], [bool; 3]) {
        let sliders = agent.take_sliders(0).expect("sliders");
        (
            [sliders.difference(), sliders.brightness(), sliders.contrast()],
            [
                sliders.difference_commanded(),
                sliders.brightness_commanded(),
                sliders.contrast_commanded(),
            ],
        )
    }

    #[test]
    fn commands_add_up_until_taken_and_are_given_once() {
        let mut agent = agent_of(request()).unwrap();
        assert_eq!(agent.take_sliders(0), None, "no brain yet");
        register(&mut agent, &[SIZE]);
        slide(&mut agent, BrainState::Running, 100, &[]);
        // Two bursts in one frame, then a second frame before the take
        slide(&mut agent, BrainState::Running, 103, &[(0, 0), (2, 1)]);
        slide(&mut agent, BrainState::Running, 104, &[(0, 2)]);
        assert_eq!(take(&mut agent), ([1.0; 3], [true; 3]));
        // A double frame, and a silent burst
        assert!(slide(&mut agent, BrainState::Running, 104, &[(0, 2)]).is_none());
        assert_eq!(take(&mut agent), ([1.0; 3], [false; 3]));
        slide(&mut agent, BrainState::Running, 105, &[]);
        assert_eq!(take(&mut agent), ([1.0; 3], [false; 3]));
        assert_eq!(agent.motor_values(0, 0), None);
        assert_eq!(agent.changed_channels(0), None);
    }

    #[test]
    fn values_hold_through_a_pause_and_a_loss_drops_the_commands() {
        let mut agent = agent_of(request()).unwrap();
        register(&mut agent, &[SIZE]);
        slide(&mut agent, BrainState::Running, 100, &[(0, 0)]);
        assert!(matches!(slide(&mut agent, BrainState::Paused, 100, &[]), Some(AgentEvent::Paused)));
        assert_eq!(take(&mut agent), ([1.0, 0.5, 0.5], [true, false, false]));
        // What was commanded before the pause ended isn't taken
        slide(&mut agent, BrainState::Running, 110, &[(3, 1)]);
        assert_eq!(take(&mut agent), ([1.0, 0.5, 0.5], [false; 3]));

        slide(&mut agent, BrainState::Running, 111, &[(0, 1)]);
        let lost = agent.state.on_time(Instant::now() + Duration::from_secs(1)).expect("silent");
        assert!(matches!(lost, AgentEvent::Lost(LostReason::Silence)));
        agent.keep(lost);
        assert_eq!(agent.take_sliders(0), None);
        // The same registration goes on
        slide(&mut agent, BrainState::Running, 112, &[]);
        assert_eq!(take(&mut agent), ([1.0, 1.0, 0.5], [false; 3]));
    }

    #[test]
    fn a_new_registration_starts_at_the_given_values() {
        let mut agent = agent_of(request()).unwrap();
        let start = SlidersState::try_new(0.1, 0.2, 0.3, 0.4).unwrap();
        assert!(agent.set_sliders_start(0, start));
        assert!(!agent.set_sliders_start(1, start));
        for _ in 0..2 {
            register(&mut agent, &[SIZE]);
            assert_eq!(agent.take_sliders(0), Some(start));
            slide(&mut agent, BrainState::Running, 100, &[(0, 1)]);
            assert_eq!(take(&mut agent), ([0.1, 1.0, 0.4], [false, true, false]));
            slide(&mut agent, BrainState::Running, 101, &[(0, 2)]);
        }
    }

    /// Two MIDI outputs of two channels and four notes, registered
    pub(in super::super) fn instruments() -> (FeagiAgent, [MidiLayout; 2]) {
        let requests = [0, 1].map(|group| {
            CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::MidiOutput))
                .with_group(group)
                .with_channels(2.try_into().unwrap())
                .with_channel_size(0, [4, 1, 1])
                .unwrap()
        });
        let layouts = requests.map(|request| match request.check().unwrap().coder().unwrap() {
            UnitCoder::Midi(layout) => layout,
            other => panic!("{other:?}"),
        });
        let mut network = ZenohConfigurationBuilder::new();
        network.set_ws_server_bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)));
        let network = network.build().unwrap();
        let mut agent = FeagiAgent::new(network, test_uuid("one"), None::<FeagiAgentIdentifier>, &requests, SafeStop::LeftToController).unwrap();
        register_instruments(&mut agent, &requests);
        (agent, layouts)
    }

    pub(in super::super) fn register_instruments(agent: &mut FeagiAgent, requests: &[CorticalUnitSpawnRequest]) {
        let node = FeagiNodeID::new_random();
        let areas = requests
            .iter()
            .enumerate()
            .flat_map(|(unit, request)| {
                let checked = request.check().unwrap();
                checked.areas(0).enumerate().map(move |(area, new)| RegisteredArea {
                    unit: unit as u8,
                    area: area as u8,
                    size: new.size(),
                })
            })
            .collect();
        let registration = AcceptedRegistration {
            units_apart: Default::default(),
            changed_sensors: Default::default(),
            skipped_kinds: 0,
            session: core::num::NonZeroU32::MIN,
            time_ms: 0,
            areas,
            stimulated_areas: Default::default(),
            has_death_signal: false,
            groups: Default::default(),
            changed_motors: Default::default(),
            deleted_units: 0,
        };
        let registered = Registered {
            sensor_key: sensor_key(node, node),
            brain_keys: brain_frame_keys(node, node),
            registration,
        };
        agent.state.registered(registered, Instant::now());
    }

    /// A burst in which these voxels fired, each in an area by its number
    pub(in super::super) fn fire(agent: &mut FeagiAgent, burst: u32, fired: &[(u16, Voxel)]) {
        let payload = midi_payload(agent, burst, fired);
        agent.state.on_frame(&payload, Instant::now(), Instant::now()).expect("a burst");
    }

    /// The brain frame of a burst in which these voxels fired
    pub(in super::super) fn midi_payload(agent: &FeagiAgent, burst: u32, fired: &[(u16, Voxel)]) -> Vec<u8> {
        let header = BrainHeader {
            state: BrainState::Running,
            session: 1,
            burst,
            sensor_note: SensorNote::Nothing,
            refused: None,
            microseconds_between_bursts: 10_000,
            has_motor_values: true,
            time_ms: 0,
        };
        let mut buffer = [0; 1024];
        let mut writer = FrameWriter::new_brain(&mut buffer, header).expect("room");
        for number in 0..4u16 {
            let size = agent.state.units.iter().find_map(|unit| match unit {
                UnitState::Midi { areas, .. } => areas.iter().find(|area| area.number == Some(number)).map(|area| area.size),
                _ => None,
            });
            let mut in_area = fired.iter().filter(|(area, _)| *area == number).peekable();
            if in_area.peek().is_some() {
                writer.start_area(number).expect("room");
            }
            for (_, voxel) in in_area {
                let place = place_of(voxel.xyz(), size.expect("registered")).expect("in the area");
                writer.write_voxel(place, voxel.strength_value()).expect("room");
            }
        }
        writer.finish().to_vec()
    }

    /// The voxels of one channel as its coder writes them, for the areas of the instrument at `unit`
    pub(in super::super) fn played(layout: MidiLayout, unit: u16, channel: u16, notes: &[f32], controls: &MidiControls) -> Vec<(u16, Voxel)> {
        let mut voxels = Vec::new();
        layout
            .encode_notes(channel, notes, |voxel| {
                voxels.push((2 * unit, voxel));
                Ok(())
            })
            .unwrap();
        layout
            .encode_controls(channel, controls, |voxel| {
                voxels.push((2 * unit + 1, voxel));
                Ok(())
            })
            .unwrap();
        voxels
    }

    #[test]
    fn a_pause_resets_all_controls_a_loss_only_the_pedal_and_both_release_the_notes() {
        let (mut agent, [first, _]) = instruments();
        let none = [None; MidiControl::COUNT];
        let all = [Some(1.0); MidiControl::COUNT];
        let mut pedal_up = all;
        pedal_up[MidiControl::Sustain as usize] = None;
        let mut held = played(first, 0, 0, &[0.0, 1.0, 0.0, 0.0], &all);
        held.extend(played(first, 0, 1, &[0.0; 4], &all));
        let silent = [0.0; 4];

        fire(&mut agent, 100, &held);
        let lost = agent.state.on_time(Instant::now() + Duration::from_secs(1)).expect("silent");
        agent.keep(lost);
        for channel in [0, 1] {
            assert_eq!(agent.motor_midi(0, channel), Some((silent.as_slice(), &pedal_up)), "channel {channel}");
        }

        fire(&mut agent, 101, &held);
        let mut buffer = [0; 64];
        let header = BrainHeader {
            state: BrainState::Paused,
            session: 1,
            burst: 101,
            sensor_note: SensorNote::Nothing,
            refused: None,
            microseconds_between_bursts: 10_000,
            has_motor_values: true,
            time_ms: 0,
        };
        let payload = FrameWriter::new_brain(&mut buffer, header).expect("room").finish();
        let paused = agent.state.on_frame(payload, Instant::now(), Instant::now());
        assert!(matches!(paused, Some(AgentEvent::Paused)));
        assert_eq!(agent.motor_midi(0, 0), Some((silent.as_slice(), &none)));
    }

    #[test]
    fn midi_notes_and_controls_are_given_per_instrument_and_released_by_a_silent_burst() {
        let (mut agent, [first, second]) = instruments();
        assert_eq!(agent.motor_shape(0, 0), Some(ValueShape::MidiNotes { channels: 2, notes: 4 }));
        assert_eq!(agent.motor_shape(0, 1), Some(ValueShape::MidiControls { channels: 2 }));
        assert_eq!(agent.motor_shape(0, 2), None);
        let all = [Some(1.0), Some(0.0), Some(1.0), Some(0.0), Some(1.0)];
        let silent = ([0.0; 4].as_slice(), &[None; MidiControl::COUNT]);

        let mut fired = played(first, 0, 1, &[0.0, 1.0, 0.0, 0.0], &all);
        fired.extend(played(second, 1, 0, &[0.0, 0.0, 0.0, 1.0], &[None; MidiControl::COUNT]));
        fire(&mut agent, 100, &fired);
        assert_eq!(agent.motor_midi(0, 1), Some(([0.0, 1.0, 0.0, 0.0].as_slice(), &all)));
        assert_eq!(agent.motor_midi(0, 0), Some(silent));
        assert_eq!(
            agent.motor_midi(1, 0),
            Some(([0.0, 0.0, 0.0, 1.0].as_slice(), &[None; MidiControl::COUNT]))
        );
        assert_eq!(agent.motor_midi(1, 1), Some(silent));
        assert_eq!(agent.motor_midi(0, 2), None);
        assert_eq!(agent.motor_midi(2, 0), None);
        assert_eq!(agent.motor_values(0, 0), None);
        assert_eq!(agent.changed_channels(0), None);

        fire(&mut agent, 101, &[]);
        for (unit, channel) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
            assert_eq!(agent.motor_midi(unit, channel), Some(silent), "{unit} {channel}");
        }

        fire(&mut agent, 102, &played(first, 0, 1, &[1.0, 0.0, 0.0, 0.0], &[None; MidiControl::COUNT]));
        assert_eq!(
            agent.motor_midi(0, 1),
            Some(([1.0, 0.0, 0.0, 0.0].as_slice(), &[None; MidiControl::COUNT]))
        );

        // A new registration starts silent
        let requests = agent.requests.clone();
        register_instruments(&mut agent, &requests);
        assert_eq!(agent.motor_midi(0, 1), Some(silent));
    }

    #[test]
    fn a_second_channel_is_refused() {
        let two = request().with_channels(2.try_into().unwrap());
        assert_eq!(agent_of(two).err(), Some(FeagiAgentError::NotSupportedYet { unit: 0 }));
    }

    //region Gaze

    /// Both areas of a gaze of two channels
    struct Gaze {
        agent: FeagiAgent,
        centre: [u32; 3],
        burst: u32,
    }

    const SIZE_AREA: [u32; 3] = [2, 1, 10];
    const PLANE: [u32; 3] = [16, 8, 1];
    const COLUMNS: [u32; 3] = [4, 1, 10];
    const NOTHING: [Option<f32>; 3] = [None; 3];

    impl Gaze {
        fn new(centre: [u32; 3]) -> Self {
            let [width, height, depth] = centre;
            let request = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::Gaze))
                .with_channels(2.try_into().unwrap())
                .with_channel_size(0, [width / 2, height, depth])
                .unwrap();
            let mut gaze = Self {
                agent: agent_of(request).unwrap(),
                centre,
                burst: 100,
            };
            gaze.agent.stop_without_brain(Duration::from_millis(450)).unwrap();
            gaze.register();
            gaze
        }

        fn register(&mut self) {
            register(&mut self.agent, &[self.centre, SIZE_AREA]);
        }

        /// The next burst, which says that the agent's sensor data was used
        fn frame(&mut self, state: BrainState, fired: &[(u8, u16, [u32; 3])]) -> Option<AgentEvent> {
            self.burst += 10;
            let now = Instant::now();
            self.agent.state.motion.sent(1, self.agent.state.time(now));
            let sizes = [self.centre, SIZE_AREA];
            let event = frame(&mut self.agent, state, self.burst, SensorNote::Used(1), &sizes, fired, now);
            if let Some(event @ AgentEvent::Lost(_)) = event {
                self.agent.keep(event);
                return None;
            }
            event
        }

        fn allow(&mut self) {
            self.frame(BrainState::Running, &[]);
            assert!(self.agent.allow_motion());
        }

        /// What a channel was commanded, as x, y and size
        fn take(&mut self, channel: u16) -> [Option<f32>; 3] {
            let GazeCommands { x, y, size } = self.agent.take_gaze(0, channel).expect("a gaze");
            [x, y, size]
        }
    }

    #[test]
    fn an_incremental_gaze_is_refused_and_an_absolute_one_taken() {
        let gaze = |frames| CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::Gaze)).with_frames(frames);
        assert_eq!(
            agent_of(gaze(Frames::Incremental)).err(),
            Some(FeagiAgentError::NotSupportedYet { unit: 0 })
        );
        assert!(agent_of(gaze(Frames::Absolute)).is_ok());
    }

    #[test]
    fn a_plane_centre_is_averaged_for_every_channel_and_the_size_is_of_one() {
        let mut gaze = Gaze::new(PLANE);
        gaze.allow();
        gaze.frame(BrainState::Running, &[(0, 0, [15, 7, 0]), (0, 1, [1, 0, 0])]);
        assert_eq!(gaze.take(0), [Some(1.0), Some(1.0), None], "the size never commanded");
        assert_eq!(gaze.take(1), [Some(1.0); 3]);
        assert_eq!(gaze.take(1), NOTHING, "given once");
        // A silent burst, and a double frame
        gaze.frame(BrainState::Running, &[]);
        assert_eq!(gaze.take(0), NOTHING);
        gaze.burst -= 10;
        assert!(gaze.frame(BrainState::Running, &[(0, 0, [0, 0, 0])]).is_none());
        assert_eq!(gaze.take(0), NOTHING);
        assert_eq!(gaze.agent.take_gaze(0, 2), None);
        assert_eq!(gaze.agent.take_gaze(1, 0), None);
        assert_eq!(gaze.agent.take_sliders(0), None);
    }

    #[test]
    fn two_deep_columns_command_each_number_of_each_channel_on_its_own() {
        let mut gaze = Gaze::new(COLUMNS);
        gaze.allow();
        // x of the first channel, then before the take y of the second
        gaze.frame(BrainState::Running, &[(0, 0, [0, 0, 0])]);
        gaze.frame(BrainState::Running, &[(0, 0, [3, 0, 9])]);
        assert_eq!(gaze.take(0), [Some(1.0), None, None]);
        assert_eq!(gaze.take(1), [None, Some(0.0), None]);
        gaze.frame(BrainState::Running, &[(0, 1, [0, 0, 9])]);
        assert_eq!(gaze.take(0), [None, None, Some(0.0)]);
        assert_eq!(gaze.take(1), NOTHING);
    }

    #[test]
    fn nothing_is_given_without_the_permission_and_nothing_from_before_after_it() {
        for centre in [PLANE, COLUMNS] {
            let mut gaze = Gaze::new(centre);
            let command = [(0, 0, [0, 0, 0]), (0, 0, [1, 0, 0]), (0, 1, [0, 0, 0])];
            let denied = |gaze: &mut Gaze| assert_eq!(gaze.agent.take_gaze(0, 0), None);
            gaze.frame(BrainState::Running, &command);
            denied(&mut gaze);
            gaze.allow();
            assert_eq!(gaze.take(0), NOTHING, "denied commands");

            // A pause with a command not yet taken
            gaze.frame(BrainState::Running, &command);
            gaze.frame(BrainState::Paused, &[]);
            denied(&mut gaze);
            gaze.frame(BrainState::Running, &command);
            denied(&mut gaze);
            gaze.allow();
            assert_eq!(gaze.take(0), NOTHING, "after a pause");

            // A permission that runs out
            gaze.frame(BrainState::Running, &command);
            while gaze.agent.may_move() {
                std::thread::yield_now();
            }
            denied(&mut gaze);
            gaze.allow();
            assert_eq!(gaze.take(0), NOTHING, "after the permission ran out");

            // The first frame after allowing gives its own burst only. Later ones give what was missed
            gaze.frame(BrainState::Running, &[(2, 1, [0, 0, 0])]);
            assert_eq!(gaze.take(0), NOTHING, "from before allowing");
            gaze.frame(BrainState::Running, &[(2, 1, [0, 0, 0])]);
            assert_eq!(gaze.take(0), [None, None, Some(1.0)], "missed while allowed");
            gaze.frame(BrainState::Paused, &[]);
            gaze.allow();
            gaze.frame(BrainState::Running, &command);
            assert!(gaze.take(0).iter().all(Option::is_some), "fresh after a resume");

            gaze.frame(BrainState::Running, &command);
            gaze.register();
            denied(&mut gaze);
            gaze.allow();
            assert_eq!(gaze.take(0), NOTHING, "after a new registration");
        }
    }

    //endregion
}
