//! The agent side: sends sensor values, gets motor values, finds a brain and re-registers after a lost connection.
//! Nothing runs in the background: call [`FeagiAgent::next_event`] often.

mod motors;
mod ordered;
mod sensors;
mod state;
pub use ordered::{MotorSnapshot, OrderedMotors};
pub use sensors::{ValueShape, LONGEST_WAIT_FOR_TIME};

pub use crate::feagi_agent_loop::agent_loop::{BurstReport, LostReason};
use crate::feagi_agent_loop::agent_loop::SILENCE;
use crate::feagi_io_units::coders::servo::DEFAULT_STEP;
use crate::feagi_io_units::GivenName;
use crate::feagi_agent_loop::connection::{ConnectionError, Node, Registered, BRAIN_FRAME_CAPACITY};
use crate::feagi_agent_loop::description::{
    write_description, Description, DescriptionRecord, UnitDescription, WriteDescriptionError, MAX_DESCRIBED_REGISTRATION_BYTES,
};
use crate::feagi_agent_loop::frames::{FrameError, SENSOR_HEADER_BYTES};
use crate::feagi_agent_loop::motor_gate::MotorGate;
use crate::feagi_agent_loop::motor_units::{is_in_steps, moves};
use crate::feagi_agent_loop::registration::{check_units, ChangesConfirmed, FeagiAgentIdentifier, StimulatedAreas, UnitSet, UnitsError, MAX_UNITS_OF_AGENT};
use crate::feagi_interop::node::agent_uuid::AgentUuidBytes;
use crate::feagi_agent_loop::safe_stop::SafeStop;
use core::future::{poll_fn, Future};
use core::pin::pin;
use core::task::Poll;
use core::time::Duration;
use crate::feagi_agent_loop::frames::{FrameWriter, SensorHeader};
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_channel::base_channels::base_channels::FeagiChannelReceiver;
use crate::basis::parallelism::feagi_channel::base_channels::base_errors::FeagiChannelReceiveError;
use crate::feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfiguration;
use crate::feagi_io_units::{AreaCoder, BooleanLayout, CoderError, CoderRule, Frames, Column, CorticalUnitSpawnRequest, GazeLayout, GazeState, Joint, JointScratch, MidiLayout, MotorUnit, PictureLayout, PointerLayout, PointerState, PoseLayout, ServoLayout, ServoState, SlidersLayout, SlidersState, SpectrumColumn, SpectrumLayout, Unit, UnitCoder};
use motors::{GridMotor, MotorArea, PercentageMotor, RotaryStop};
use sensors::{SensorArea, SensorLayout};
use state::AgentState;
use std::time::Instant;

/// How long [`FeagiAgent::next_event`] sleeps between looking for a brain frame
const POLL_INTERVAL: Duration = Duration::from_micros(500);
/// By the places of the units
#[derive(Clone, Copy, Default)]
struct ToConfirm {
    motors: UnitSet,
    sensors: UnitSet,
    deleted_units: u8,
}

/// How often the async wait looks for the reply to a registration
const ATTEMPT_POLL_INTERVAL: Duration = Duration::from_millis(5);

//region Events

/// A program may ignore events it doesn't know: what a body needs to stop also shows without them, some in `is_connected` and some
/// in the motor values, so check both
#[non_exhaustive]
#[allow(clippy::large_enum_variant)] // Given one at a time
#[derive(Debug)]
pub enum AgentEvent {
    /// Nothing happened within the time to wait
    Nothing,
    /// Registered with a brain. Motion needs a new permission, see [`FeagiAgent::allow_motion`]
    Connected {
        /// The group each unit has in the brain, in the order of the units. It can differ from the one asked for
        groups: heapless::Vec<u16, MAX_UNITS_OF_AGENT>,
        /// The motor units that the brain made, resized, took over or completed since motion was last allowed, as
        /// [`FeagiAgent::changed_motors`] gives them. Their wiring may now drive other joints than before: if there is
        /// one, don't allow motion by itself, let a person look first.
        ///
        /// These motors changed. They may now move differently, so make sure the embodiment is safe before you allow movement
        ///
        /// An empty set doesn't cover another brain, or wiring that was edited
        changed_motors: UnitSet,
        /// The same for sensor units: what they report may now reach other places of the brain. They don't hold back
        /// [`FeagiAgent::allow_motion`]
        changed_sensors: UnitSet,
        /// Units the brain deleted since the program was last told, as they were not asked for any more. Their names are
        /// in the brain's log and over REST
        deleted_units: u8,
    },
    /// Could not register. Is tried again by itself, except that an agent that stays connected elsewhere for longer than
    /// the lease is given up, see [`FeagiAgent::has_stopped_connecting`]
    NotConnected(ConnectionError),
    /// A burst ran, and the motor values are those after it
    Burst(BurstReport),
    /// No bursts run, and the motor values won't change until they do. Given once
    Paused,
    /// No motor values come any more, until `Connected` or the next `Burst`. Given once for each reason. Without
    /// [`FeagiAgent::stop_without_brain`] silence keeps the permission: rotary motors and servos stop, other values stay
    Lost(LostReason),
}

#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FeagiAgentError {
    #[error(transparent)]
    Units(#[from] UnitsError),
    #[error("An agent can have up to {MAX_UNITS_OF_AGENT} units")]
    TooManyUnits,
    #[error("Unit {unit} is of a kind agents can't handle yet")]
    NotSupportedYet { unit: u8 },
    #[error("Unit {unit} (counting from 0) can't give its values burst by burst. This works only for numbers, grids and MIDI that move nothing")]
    NotOrdered { unit: u8 },
    #[error("Unit {unit} (counting from 0) can't be used here, because this agent only shows what the brain gives. Use only poses and miscellaneous outputs here, and a normal agent for the others")]
    NotForDisplay { unit: u8 },
    #[error("An agent that only shows what the brain gives moves nothing, so it has no stop time to set")]
    DisplayMovesNothing,
    #[error("The agent has no such sensor")]
    NoSuchSensor,
    #[error("This sensor can't take that kind of value. Send the kind it was made for: numbers, picture, sound, text or on/off.")]
    OtherKindOfSensor,
    #[error("The value can't be sent: {0}")]
    Value(CoderError),
    #[error("There is no rotary motor with this unit number that takes a speed. Check the unit number, and that the motor is set to take a speed, not to move in steps.")]
    NoSuchRotaryMotor,
    #[error("The time the body may go on without its brain before it stops must be from 0.45 to {} seconds.", .longest_ms / 1000)]
    StopTimeRefused { longest_ms: u32 },
    #[error("The time a rotary motor keeps its speed after the brain's last command must be from 0.2 to 2 seconds.")]
    RotaryStopTimeRefused,
}

/// Why a value that had to arrive did not
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotConfirmed {
    #[error("The brain stopped controlling this agent before it confirmed the value. The library doesn't stop the body: your program has to")]
    Lost(LostReason),
    /// No answer in time. `sensor` has the oldest value of the data frame that was waited for
    #[error(
        "FEAGI didn't confirm the data frame with the value of {sensor} in time, so its values may not have been used. \
         FEAGI may be paused, or the connection may be slow. Check both, then set new values and send them{}",
        .sensor.hint()
    )]
    TimedOut { sensor: SensorName },
    /// FEAGI refused the data frame for its age. None when the sensor with its oldest value isn't known any more
    #[error("{}", RefusedWhenWaited(.0.clone()))]
    TooOld(Option<TooOldData>),
    #[error("There is no new sensor value to send. Set one after the program is connected to FEAGI")]
    NothingNew,
}

/// How a sensor is named to a person: by the name the agent gave it, else by its kind, as a program's number for it says
/// nothing
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SensorName {
    pub kind: &'static str,
    /// From [`FeagiAgent::describe`], as it was when the agent registered
    pub name: Option<GivenName>,
    /// The agent has more than one sensor of this kind
    pub is_one_of_several: bool,
}

impl core::fmt::Display for SensorName {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        if let Some(name) = &self.name {
            write!(formatter, "the sensor \"{}\" ({})", name.as_str(), self.kind)
        } else if self.is_one_of_several {
            write!(formatter, "one of the \"{}\" sensors", self.kind)
        } else {
            write!(formatter, "the \"{}\" sensor", self.kind)
        }
    }
}

impl SensorName {
    /// Said after a message about this sensor, where the message can't tell which one it was
    fn hint(&self) -> &'static str {
        if self.is_one_of_several && self.name.is_none() {
            ". Give your sensors names to see which one it was"
        } else {
            ""
        }
    }
}

/// A data frame that was refused for its age: the sensor with its oldest value, and the limit
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TooOldData {
    pub sensor: SensorName,
    pub limit_ms: u32,
}

impl core::fmt::Display for TooOldData {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            formatter,
            "The value of {} was older than {} seconds, so FEAGI didn't use any value in the data frame. Send new values \
             for all its sensors{}",
            self.sensor,
            Seconds(self.limit_ms),
            self.sensor.hint()
        )
    }
}

/// Milliseconds as seconds, with no more digits than say the value
struct Seconds(u32);

impl core::fmt::Display for Seconds {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let (mut thousandths, mut digits) = (self.0 % 1000, 3);
        while digits > 1 && thousandths % 10 == 0 {
            thousandths /= 10;
            digits -= 1;
        }
        write!(formatter, "{}.{thousandths:0digits$}", self.0 / 1000)
    }
}

/// What a program that waited for a refused frame is told
struct RefusedWhenWaited(Option<TooOldData>);

impl core::fmt::Display for RefusedWhenWaited {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let Some(TooOldData { sensor, limit_ms }) = &self.0 else {
            return FrameError::TooOld.fmt(formatter);
        };
        write!(
            formatter,
            "The value of {sensor} was older than {} seconds when it reached FEAGI, so FEAGI didn't use any value in the \
             data frame. Set new values and send them. If this happens again, check for a slow connection{}",
            Seconds(*limit_ms),
            sensor.hint()
        )
    }
}

//endregion

//region Units

enum UnitState {
    Sensor {
        /// As users see it
        kind: &'static str,
        /// Of the registration in force
        name: Option<GivenName>,
        areas: Vec<SensorArea>,
        has_new: bool,
        /// If any channel ever got a value
        was_set: bool,
    },
    Percentages {
        /// If its values are steps, which an agent can't read yet
        in_steps: bool,
        is_movable: bool,
        areas: Vec<MotorArea>,
        motors: Vec<PercentageMotor>,
        changed: Vec<bool>,
        scratch: Vec<Column>,
        /// Only for a rotary motor that takes speeds
        stop: Option<RotaryStop>,
    },
    Grids {
        areas: Vec<MotorArea>,
        motors: Vec<GridMotor>,
        changed: Vec<bool>,
        is_movable: bool,
    },
    Pictures {
        areas: Vec<MotorArea>,
        layout: PictureLayout,
        /// One byte per colour, channel after channel
        bytes: Vec<u8>,
        changed: Vec<bool>,
    },
    Spectra {
        areas: Vec<MotorArea>,
        layout: SpectrumLayout,
        /// Channel after channel
        columns: Vec<SpectrumColumn>,
        changed: Vec<bool>,
    },
    Poses {
        areas: Vec<MotorArea>,
        layout: PoseLayout,
        /// Channel after channel
        joints: Vec<Option<Joint>>,
        /// Of one channel, while a burst is read
        scratch: Vec<JointScratch>,
        /// Which channels got a joint since the brain may move the body
        commanded: Vec<bool>,
        changed: Vec<bool>,
    },
    Switches {
        areas: Vec<MotorArea>,
        layout: BooleanLayout,
        /// In the last burst
        on: Vec<bool>,
        /// Which channels were on since the brain may move the body
        commanded: Vec<bool>,
        changed: Vec<bool>,
    },
    Servo {
        areas: Vec<MotorArea>,
        layout: ServoLayout,
        states: Vec<ServoState>,
        /// In the last burst
        fired: Vec<bool>,
        changed: Vec<bool>,
        scratch: Vec<Column>,
    },
    /// Three axes per channel, each with a slot of the gate
    Pointer {
        /// The low end of an axis: -1 for angles, else 0. The high end is 1
        lowest: i8,
        /// If the brain pushes the axes instead of naming a place
        in_steps: bool,
        areas: Vec<MotorArea>,
        layout: PointerLayout,
        states: Vec<PointerState>,
        /// In the last burst
        fired: Vec<bool>,
        changed: Vec<bool>,
        scratch: Vec<Column>,
    },
    Gaze {
        areas: Vec<MotorArea>,
        layout: GazeLayout,
        states: Vec<GazeState>,
        /// The decoder marks the channels here. The program reads the flags of each state
        changed: Vec<bool>,
        scratch: Vec<Column>,
    },
    Sliders {
        areas: Vec<MotorArea>,
        layout: SlidersLayout,
        /// Where they stand at each new registration
        start: SlidersState,
        state: SlidersState,
        scratch: Vec<Column>,
    },
    /// The notes and controls of an instrument, decoded together
    Midi {
        areas: Vec<MotorArea>,
        layout: MidiLayout,
        /// The notes of all channels, one after the other
        notes: Vec<f32>,
        /// The controls of all channels, one after the other
        controls: Vec<Option<f32>>,
        /// The coder flags the channels it read
        changed: Vec<bool>,
        scratch: Vec<Column>,
    },
}

impl UnitState {
    fn new(unit: u8, request: &CorticalUnitSpawnRequest) -> Result<Self, FeagiAgentError> {
        let not_supported = FeagiAgentError::NotSupportedYet { unit };
        let checked = request.check().map_err(|reason| UnitsError::Unit { unit, reason })?;
        let coder = checked.coder().map_err(|_| not_supported)?;
        // On/off has no form for changes
        if request.unit().definition().coder == CoderRule::Boolean && request.frames() == Frames::Incremental {
            return Err(not_supported);
        }
        let sizes: Vec<[u32; 3]> = checked.areas(0).map(|area| area.size()).collect();
        let channels = usize::from(request.channels().get());
        let motor_areas = || {
            sizes
                .iter()
                .map(|size| MotorArea {
                    size: *size,
                    number: None,
                    voxels: Vec::new(),
                })
                .collect()
        };
        let scratch = vec![Column::default(); coder.scratch_columns()];
        let sensor_area = |layout, size: &[u32; 3]| SensorArea {
            layout,
            size: *size,
            channels: vec![Vec::new(); channels],
            dates: vec![None; channels],
            is_new: vec![false; channels],
            spare: Vec::new(),
            bytes: Vec::new(),
            number: None,
            is_changes: false,
        };
        let sensor = |areas| Self::Sensor {
            kind: request.unit().definition().name,
            name: None,
            areas,
            has_new: false,
            was_set: false,
        };
        match (request.unit(), coder) {
            (Unit::Sensor(_), UnitCoder::Areas(coders)) => {
                let areas = coders
                    .iter()
                    .zip(&sizes)
                    .map(|(coder, size)| {
                        let layout = match coder {
                            AreaCoder::Percentage(layout) => SensorLayout::Percentage(*layout),
                            AreaCoder::Grid(layout) => SensorLayout::Grid(*layout),
                            AreaCoder::Picture(layout) => SensorLayout::Picture(*layout),
                            AreaCoder::Spectrum(layout) => SensorLayout::Spectrum(*layout),
                            AreaCoder::Text(layout) => SensorLayout::Text(*layout),
                            AreaCoder::Boolean(layout) => SensorLayout::Boolean(*layout),
                            _ => return Err(not_supported),
                        };
                        Ok(SensorArea {
                            layout,
                            size: *size,
                            channels: vec![Vec::new(); channels],
                            dates: vec![None; channels],
                            is_new: vec![false; channels],
                            spare: Vec::new(),
                            bytes: Vec::new(),
                            number: None,
                            is_changes: request.frames() == Frames::Incremental,
                        })
                    })
                    .collect::<Result<_, _>>()?;
                Ok(sensor(areas))
            }
            (Unit::Sensor(_), UnitCoder::Midi(layout)) => {
                let layouts = [SensorLayout::MidiNotes(layout), SensorLayout::MidiControls(layout)];
                Ok(sensor(
                    layouts.into_iter().zip(&sizes).map(|(layout, size)| sensor_area(layout, size)).collect(),
                ))
            }
            (Unit::Motor(_), UnitCoder::Midi(layout)) => Ok(Self::Midi {
                areas: motor_areas(),
                layout,
                notes: vec![0.0; layout.notes_total()],
                controls: vec![None; layout.controls_total()],
                changed: vec![false; channels],
                scratch,
            }),
            (Unit::Motor(motor), UnitCoder::Areas(coders)) if matches!(coders.get(0), Some(AreaCoder::Grid(_))) => {
                let motors = coders
                    .iter()
                    .map(|coder| match coder {
                        AreaCoder::Grid(layout) => Ok(GridMotor {
                            layout: *layout,
                            values: vec![0.0; layout.values_total()],
                        }),
                        _ => Err(not_supported),
                    })
                    .collect::<Result<_, _>>()?;
                Ok(Self::Grids {
                    is_movable: moves(motor),
                    areas: motor_areas(),
                    motors,
                    changed: vec![false; channels],
                })
            }
            // A picture of steps says how much to change pixels, which an agent can't read yet
            (Unit::Motor(_), UnitCoder::Areas(coders)) if matches!(coders.get(0), Some(AreaCoder::Picture(_))) => {
                let Some(AreaCoder::Picture(layout)) = coders.get(0).copied() else { return Err(not_supported) };
                if checked.areas(0).any(|area| is_in_steps(area.unit_area().coding())) {
                    return Err(not_supported);
                }
                Ok(Self::Pictures {
                    areas: motor_areas(),
                    layout,
                    bytes: vec![0; layout.bytes_total().map_err(|_| not_supported)?],
                    changed: vec![false; channels],
                })
            }
            (Unit::Motor(_), UnitCoder::Areas(coders)) if matches!(coders.get(0), Some(AreaCoder::Spectrum(_))) => {
                let Some(AreaCoder::Spectrum(layout)) = coders.get(0).copied() else { return Err(not_supported) };
                Ok(Self::Spectra {
                    areas: motor_areas(),
                    layout,
                    columns: vec![SpectrumColumn::default(); layout.columns_total()],
                    changed: vec![false; channels],
                })
            }
            (Unit::Motor(_), UnitCoder::Areas(coders)) if matches!(coders.get(0), Some(AreaCoder::Pose(_))) => {
                let Some(AreaCoder::Pose(layout)) = coders.get(0).copied() else { return Err(not_supported) };
                Ok(Self::Poses {
                    areas: motor_areas(),
                    layout,
                    joints: vec![None; layout.joints_total()],
                    scratch: vec![JointScratch::default(); layout.scratch_joints()],
                    commanded: vec![false; channels],
                    changed: vec![false; channels],
                })
            }
            (Unit::Motor(_), UnitCoder::Areas(coders)) if matches!(coders.get(0), Some(AreaCoder::Boolean(_))) => {
                let Some(AreaCoder::Boolean(layout)) = coders.get(0).copied() else { return Err(not_supported) };
                Ok(Self::Switches {
                    areas: motor_areas(),
                    layout,
                    on: vec![false; channels],
                    commanded: vec![false; channels],
                    changed: vec![false; channels],
                })
            }
            (Unit::Motor(motor), UnitCoder::Areas(coders)) => {
                let motors = coders
                    .iter()
                    .map(|coder| match coder {
                        AreaCoder::Percentage(layout) => Ok(PercentageMotor {
                            layout: *layout,
                            values: vec![0.0; layout.values_total() as usize],
                        }),
                        _ => Err(not_supported),
                    })
                    .collect::<Result<_, _>>()?;
                let in_steps = checked.areas(0).any(|area| is_in_steps(area.unit_area().coding()));
                Ok(Self::Percentages {
                    is_movable: moves(motor),
                    in_steps,
                    stop: (motor == MotorUnit::RotaryMotor && !in_steps).then(|| RotaryStop::new(channels)),
                    areas: motor_areas(),
                    motors,
                    changed: vec![false; channels],
                    scratch,
                })
            }
            (Unit::Motor(_), UnitCoder::Servo(layout)) => Ok(Self::Servo {
                areas: motor_areas(),
                layout,
                states: vec![ServoState::new(); channels],
                fired: vec![false; channels],
                changed: vec![false; channels],
                scratch,
            }),
            // One column per channel is a speed, not a place, which an agent can't read yet
            (Unit::Motor(motor), UnitCoder::Pointer(layout)) if layout.scratch_columns() > channels => Ok(Self::Pointer {
                lowest: if motor == MotorUnit::AngularPointer { -1 } else { 0 },
                in_steps: checked.areas(0).any(|area| is_in_steps(area.unit_area().coding())),
                areas: motor_areas(),
                layout,
                states: vec![PointerState::default(); channels],
                fired: vec![false; channels],
                changed: vec![false; channels],
                scratch,
            }),
            // The layout only resolves absolute values
            (Unit::Motor(_), UnitCoder::Gaze(layout)) if request.frames() == Frames::Absolute => Ok(Self::Gaze {
                areas: motor_areas(),
                layout,
                states: vec![GazeState::new(); channels],
                changed: vec![false; channels],
                scratch,
            }),
            // An area of sliders has no columns for a second channel
            (Unit::Motor(_), UnitCoder::Sliders(layout)) if channels == 1 => Ok(Self::Sliders {
                areas: motor_areas(),
                layout,
                start: SlidersState::new(),
                state: SlidersState::new(),
                scratch,
            }),
            _ => Err(not_supported),
        }
    }

    /// If it can move something, so that it needs the permission. On/off outputs, poses, servos, pointers and gazes always do
    fn is_movable(&self) -> bool {
        match self {
            Self::Sensor { .. } | Self::Pictures { .. } | Self::Spectra { .. } | Self::Sliders { .. } | Self::Midi { .. } => false,
            Self::Percentages { is_movable, .. } | Self::Grids { is_movable, .. } => *is_movable,
            Self::Switches { .. } | Self::Poses { .. } | Self::Servo { .. } | Self::Pointer { .. } | Self::Gaze { .. } => true,
        }
    }

    fn set_area_number(&mut self, area: u8, number: u16) {
        let area = usize::from(area);
        let slot = match self {
            Self::Sensor { areas, .. } => areas.get_mut(area).map(|area| &mut area.number),
            Self::Percentages { areas, .. }
            | Self::Grids { areas, .. }
            | Self::Pictures { areas, .. }
            | Self::Switches { areas, .. }
            | Self::Poses { areas, .. }
            | Self::Spectra { areas, .. }
            | Self::Servo { areas, .. }
            | Self::Pointer { areas, .. }
            | Self::Gaze { areas, .. }
            | Self::Sliders { areas, .. }
            | Self::Midi { areas, .. } => areas.get_mut(area).map(|area| &mut area.number),
        };
        if let Some(slot) = slot {
            *slot = Some(number);
        }
    }
}

//endregion

/// One event for two that the program didn't take in between: the newest loss, or a pause, goes before bursts, else the
/// newest burst, with what only the older one said
fn merge(older: Option<AgentEvent>, newer: AgentEvent) -> AgentEvent {
    match (older, newer) {
        (Some(AgentEvent::Burst(older)), AgentEvent::Burst(mut newer)) => {
            newer.is_dead |= older.is_dead;
            newer.refused = newer.refused.or(older.refused);
            AgentEvent::Burst(newer)
        }
        (_, newer @ AgentEvent::Lost(_)) => newer,
        (Some(older @ AgentEvent::Lost(_)), _) => older,
        (Some(older @ AgentEvent::Paused), _) => older,
        (_, newer) => newer,
    }
}

pub struct FeagiAgent {
    zenoh_config: ZenohConfiguration,
    agent_uuid: AgentUuidBytes,
    agent_id: Option<FeagiAgentIdentifier>,
    requests: heapless::Vec<CorticalUnitSpawnRequest, MAX_UNITS_OF_AGENT>,
    state: AgentState,
    /// Made at the first attempt, and again after it ended
    node: Option<Node>,
    /// An event of frames that were read while the program set a value, to give at the next look
    pending: Option<AgentEvent>,
    /// Of the newest registration
    groups: heapless::Vec<u16, MAX_UNITS_OF_AGENT>,
    /// Since motion was last allowed
    changed_motors: UnitSet,
    /// Since motion was last allowed
    deleted_units: u8,
    /// The sensor units, as [`Self::changed_motors`] is for motors
    changed_sensors: UnitSet,
    /// What the brain is still to be told that the program knows
    to_confirm: ToConfirm,
    /// Since when the brain says that this agent is connected elsewhere
    elsewhere_since: Option<Instant>,
    /// `Connected` was not given to the program yet, as it came while a value was waited for
    tell_connected: bool,
    /// A body died, in a burst that was not given as it came with a pause: the next burst given says so
    death_unsaid: bool,
    /// The same for a refusal
    refused_unsaid: Option<(u32, FrameError)>,
    /// The frames that waited had filled their queue, so newer ones were dropped and the brain's time is behind
    stale_time: bool,
    /// When the newest sensor frame went
    last_sent: Option<Instant>,
    /// Written for the registration
    description: Vec<u8>,
}

impl FeagiAgent {
    /// Connects to the first brain it finds, the first time [`Self::next_event`] is called. `safe_stop` says who brings the
    /// body to a safe state when no brain controls it.
    ///
    /// The brain keeps this agent's areas and their wiring by `agent_uuid`: make it once, keep it, and run one program per
    /// UUID. `agent_id` is only a name for people. Give the full list of `units` at once: whatever is left out is deleted
    /// from the brain, with its wiring. A device that is switched off stays in the list
    ///
    /// Make the UUID once and keep it. An agent with a new UUID gets new, empty areas
    pub fn new(
        zenoh_config: ZenohConfiguration,
        agent_uuid: AgentUuidBytes,
        agent_id: impl Into<Option<FeagiAgentIdentifier>>,
        units: &[CorticalUnitSpawnRequest],
        safe_stop: SafeStop,
    ) -> Result<Self, FeagiAgentError> {
        // Nothing to do for the only choice there is. Another one doesn't compile until it is handled
        let SafeStop::LeftToController = safe_stop;
        let requests = heapless::Vec::from_slice(units).map_err(|_| FeagiAgentError::TooManyUnits)?;
        let max_bytes = SENSOR_HEADER_BYTES + usize::try_from(check_units(units)?).expect("the number of voxels is limited");
        let units = units
            .iter()
            .enumerate()
            .map(|(unit, request)| UnitState::new(unit as u8, request))
            .collect::<Result<Vec<_>, _>>()?;
        let (slots, motor_slots) = motors::gate_slots(&units);
        Ok(Self {
            zenoh_config,
            agent_uuid,
            agent_id: agent_id.into(),
            requests,
            state: AgentState::new(units, MotorGate::new(slots), motor_slots, max_bytes, Instant::now()),
            node: None,
            pending: None,
            groups: heapless::Vec::new(),
            changed_motors: UnitSet::default(),
            changed_sensors: UnitSet::default(),
            to_confirm: ToConfirm::default(),
            deleted_units: 0,
            elsewhere_since: None,
            tell_connected: false,
            death_unsaid: false,
            refused_unsaid: None,
            stale_time: false,
            last_sent: None,
            description: Vec::new(),
        })
    }

    /// An agent that only shows poses and miscellaneous outputs, without permission to move. Never connect these values to
    /// anything that moves or switches: for that use [`Self::new`] and [`Self::allow_motion`], which is always false here.
    /// A pose stays until the brain gives another, see [`Self::changed_channels`]. Give it a UUID of its own: with that of a
    /// robot, the robot's areas would be deleted
    pub fn display_only(
        zenoh_config: ZenohConfiguration,
        agent_uuid: AgentUuidBytes,
        agent_id: impl Into<Option<FeagiAgentIdentifier>>,
        units: &[CorticalUnitSpawnRequest],
    ) -> Result<Self, FeagiAgentError> {
        let is_shown = |request: &CorticalUnitSpawnRequest| {
            matches!(request.unit(), Unit::Motor(MotorUnit::PoseEstimation | MotorUnit::MiscOutput))
        };
        if let Some(unit) = units.iter().position(|request| !is_shown(request)) {
            return Err(FeagiAgentError::NotForDisplay { unit: u8::try_from(unit).map_err(|_| FeagiAgentError::TooManyUnits)? });
        }
        let mut agent = Self::new(zenoh_config, agent_uuid, agent_id, units, SafeStop::LeftToController)?;
        agent.state.show_only();
        Ok(agent)
    }

    pub fn is_connected(&self) -> bool {
        self.state.link.is_connected()
    }

    /// Ends the wait after [`LostReason::Replaced`]. It is refused as long as the other program is connected
    pub fn connect_again(&mut self) {
        self.elsewhere_since = None;
        self.state.connect_again(Instant::now());
    }

    /// Asks for this many brain frames per second instead of one after every burst, from the next registration on. The brain
    /// refuses more than its burst rate.
    /// With [`Self::stop_without_brain`], a body that can move keeps [`Self::allow_motion`] with 5 a second or more on a
    /// brain of 10 bursts a second or more. On a slower brain only a frame after every burst keeps it.
    /// With a low motor rate, an overloaded computer can stop the body although the brain still runs; a higher rate makes this less likely.
    pub fn set_motor_rate(&mut self, motor_rate_hz: Option<f32>) {
        self.state.link.set_motor_rate(motor_rate_hz);
    }

    /// Says what the units and channels are called and what their values mean, from the next registration on. Takes the place
    /// of what was said before
    pub fn describe(&mut self, records: &[DescriptionRecord<'_>]) -> Result<(), WriteDescriptionError> {
        let mut description = vec![0; MAX_DESCRIBED_REGISTRATION_BYTES];
        let length = write_description(&mut description, 0, &self.requests, records)?;
        description.truncate(length);
        description.shrink_to_fit();
        self.description = description;
        Ok(())
    }

    /// Connects to the network now, if the agent isn't on it, and waits for that. It doesn't look for a brain.
    ///
    /// A program that uses [`Self::next_event_async`] on a runtime with only one thread has to call this before the
    /// runtime starts, and again until it succeeds: Zenoh panics when it connects on such a thread, and this fails while
    /// no brain is running. Others need not call it. After the network ended by itself, the next attempt connects again,
    /// which panics on such a runtime too
    pub fn open_network(&mut self) -> Result<(), ConnectionError> {
        block_on_thread(self.open_node())
    }

    async fn open_node(&mut self) -> Result<(), ConnectionError> {
        if self.node.is_none() {
            self.node = Some(Node::open(self.zenoh_config.clone()).await?);
        }
        Ok(())
    }

    /// Call it once after every `Connected`, when it is safe to move: from then on the brain can move the body at any time, also
    /// by itself after a pause or a gap. False while not registered.
    /// False too until [`Self::next_event`] gave the `Connected` of this registration, also one that came during
    /// [`Self::send_confirmed`]: see its [`AgentEvent::Connected::changed_motors`] first
    /// With [`Self::stop_without_brain`] again after every loss or pause, and false until a fast enough brain gets what is sent
    pub fn allow_motion(&mut self) -> bool {
        self.read_waiting();
        let now = self.state.time(Instant::now());
        let is_allowed = !self.tell_connected && self.state.shown.is_none() && self.state.motion.allow(now);
        if is_allowed {
            self.to_confirm.motors.add(self.changed_motors);
            self.to_confirm.sensors.add(self.changed_sensors);
            self.to_confirm.deleted_units = self.deleted_units;
            self.changed_motors = UnitSet::default();
            self.changed_sensors = UnitSet::default();
            self.deleted_units = 0;
            self.send_confirmation();
        }
        is_allowed
    }

    /// The motor units that the brain made, resized, took over or completed, over all registrations since motion was
    /// last allowed. See [`AgentEvent::Connected`]
    pub fn changed_motors(&self) -> UnitSet {
        self.changed_motors
    }

    /// Stops the body once it is `after` without its brain (off by default, 0.5 s suggested, from 0.45 s to the lease).
    /// Ends the permission to move. Needs 6 bursts a second or more up to 0.5 s, else 3 bursts or more within `after`.
    /// With a time close to the shortest one, an overloaded computer can stop the body although the brain still runs; a longer time makes this less likely.
    pub fn stop_without_brain(&mut self, after: Duration) -> Result<(), FeagiAgentError> {
        if self.state.shown.is_some() {
            return Err(FeagiAgentError::DisplayMovesNothing);
        }
        let longest = self.state.link.lease();
        if !(SILENCE..=longest).contains(&after) {
            let longest_ms = u32::try_from(longest.as_millis()).unwrap_or(u32::MAX);
            return Err(FeagiAgentError::StopTimeRefused { longest_ms });
        }
        self.state.motion.stop_without_brain(after);
        Ok(())
    }

    /// If the FEAGI refresh rate is too low for [`Self::stop_without_brain`], which is why [`Self::allow_motion`] is false
    pub fn is_brain_too_slow(&self) -> bool {
        self.state.motion.is_brain_too_slow()
    }

    /// If the brain may move the body now. It doesn't show a gap: see [`Self::is_connected`]
    pub fn may_move(&self) -> bool {
        self.state.may_move(Instant::now())
    }

    /// Waits for the next thing to happen, for about as long as `wait`. Finding FEAGI and registering go on over as many
    /// calls as they take, also while FEAGI changes the brain for this agent, so a program's loop goes on. Only connecting
    /// to the network blocks longer, see [`Self::open_network`]. A slow program waits in it, not in a sleep: commands that
    /// wait unread for 0.45 s are dropped. With a servo that reports, report again after a long wait, before you read.
    pub fn next_event(&mut self, wait: Duration) -> AgentEvent {
        if let Some(event) = self.untold_connected() {
            return event;
        }
        let event = self.wait_event(wait);
        self.told(event)
    }

    /// The `Connected` of the registration that goes on, if the program didn't get it yet
    fn untold_connected(&mut self) -> Option<AgentEvent> {
        if !core::mem::take(&mut self.tell_connected) || !self.state.link.is_registered() {
            return None;
        }
        self.confirm_changes();
        Some(self.connected_event())
    }

    fn told(&mut self, event: AgentEvent) -> AgentEvent {
        if matches!(event, AgentEvent::Connected { .. }) {
            self.tell_connected = false;
            self.confirm_changes();
        }
        event
    }

    /// [`Self::next_event`] for the library's own waits, which leaves `Connected` to be given to the program
    fn wait_event(&mut self, wait: Duration) -> AgentEvent {
        let end = Instant::now() + wait;
        loop {
            if let Some(event) = self.pending.take() {
                return event;
            }
            if self.is_attempting() {
                if let Some(event) = self.poll_attempt() {
                    return event;
                }
            } else if self.state.attempt_is_due(Instant::now()) {
                if let Some(event) = self.start_attempt() {
                    return event;
                }
            }
            if let Some(event) = self.try_next_event() {
                return event;
            }
            let remaining = end.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return AgentEvent::Nothing;
            }
            std::thread::sleep(remaining.min(POLL_INTERVAL));
        }
    }

    /// Like [`Self::next_event`], without blocking the thread while it waits. `sleep` is the timer of the program's
    /// runtime, such as `tokio::time::sleep`: it gives a future that ends after the time it gets. The agent asks for
    /// one that ends when it has something to do, so a lost brain is noticed during a long `wait` as well.
    ///
    /// The future may be dropped at any time: no brain frame is lost, and the next call goes on waiting for the reply to a
    /// registration that was sent.
    /// Connecting to the network still blocks, see [`Self::open_network`]
    pub async fn next_event_async<Sleep, Wait>(&mut self, wait: Duration, sleep: Sleep) -> AgentEvent
    where
        Sleep: FnMut(Duration) -> Wait,
        Wait: Future<Output = ()>,
    {
        if let Some(event) = self.untold_connected() {
            return event;
        }
        let event = self.wait_event_async(wait, sleep).await;
        self.told(event)
    }

    async fn wait_event_async<Sleep, Wait>(&mut self, wait: Duration, mut sleep: Sleep) -> AgentEvent
    where
        Sleep: FnMut(Duration) -> Wait,
        Wait: Future<Output = ()>,
    {
        let end = Instant::now() + wait;
        loop {
            if let Some(event) = self.pending.take() {
                return event;
            }
            if self.is_attempting() {
                if let Some(event) = self.poll_attempt() {
                    return event;
                }
            } else if self.state.attempt_is_due(Instant::now()) {
                if let Err(error) = self.open_node().await {
                    return self.not_connected(error);
                }
                if let Some(event) = self.start_attempt() {
                    return event;
                }
            }
            if let Some(event) = self.try_next_event() {
                return event;
            }
            let now = Instant::now();
            if now >= end {
                return AgentEvent::Nothing;
            }
            let mut wake_at = self.state.wake_at().map_or(end, |at| at.min(end));
            // A program that waits here looks on, as in `next_event`: else its servos would count it as gone
            if self.state.link.is_registered() {
                wake_at = wake_at.min(now + SILENCE / 2);
            }
            // Looked at again soon, as the reply has no timer of its own
            if self.is_attempting() {
                wake_at = end.min(now + ATTEMPT_POLL_INTERVAL);
            }
            let timer = sleep(wake_at.saturating_duration_since(now));
            // Without a registration, what arrives is of no use
            let Some(node) = self.node.as_ref().filter(|_| self.state.link.is_registered()) else {
                timer.await;
                continue;
            };
            let event = {
                let mut frame = pin!(FeagiChannelReceiver::async_recv_ref(node.brain_frames()));
                let mut timer = pin!(timer);
                let state = &mut self.state;
                // No await between taking a frame and giving its event, or a dropped future would lose it
                poll_fn(|context| {
                    if let Poll::Ready(received) = frame.as_mut().poll(context) {
                        // A closed channel is seen at the next look
                        let event = match &received {
                            Ok(item) => item.0.as_ref().and_then(|sample| state.on_sample(sample, Instant::now())),
                            Err(_) => None,
                        };
                        return Poll::Ready(event);
                    }
                    timer.as_mut().poll(context).map(|()| None)
                })
                .await
            };
            if let Some(event) = event {
                self.keep(event);
                // With what else arrived in the meantime
                if let Some(event) = self.try_next_event() {
                    return event;
                }
            }
        }
    }

    /// Reads all brain frames that wait, without waiting for one, then looks at the time. What they say makes one event,
    /// kept for the next look
    fn read_waiting(&mut self) {
        let mut taken = 0;
        let mut is_closed = false;
        while self.state.link.is_registered() {
            let Some(node) = self.node.as_ref() else { break };
            let event = match FeagiChannelReceiver::try_recv_ref(node.brain_frames()) {
                Ok(item) => {
                    taken += 1;
                    let Some(sample) = &item.0 else { continue };
                    self.state.on_sample(sample, Instant::now())
                }
                Err(error) => {
                    is_closed = matches!(error, FeagiChannelReceiveError::ChannelClosed);
                    break;
                }
            };
            if let Some(event) = event {
                self.keep(event);
            }
        }
        if is_closed {
            self.node = None;
            if let Some(event) = self.state.network_ended(Instant::now()) {
                self.keep(event);
            }
        }
        if taken >= BRAIN_FRAME_CAPACITY {
            self.stale_time = true;
        } else if taken > 0 {
            self.stale_time = false;
        }
        if let Some(event) = self.state.on_time(Instant::now()) {
            self.keep(event);
        }
    }

    /// Adds an event to what waits to be given. A pause loses no death and no refusal
    fn keep(&mut self, event: AgentEvent) {
        // What a lost brain commanded is stale, also when the same registration goes on after a silence
        let is_loss = matches!(event, AgentEvent::Lost(_));
        if is_loss {
            self.state.units.iter_mut().for_each(UnitState::forget_commands);
        }
        let is_death = |event: &AgentEvent| matches!(event, AgentEvent::Burst(report) if report.is_dead);
        let has_death = self.pending.as_ref().is_some_and(is_death) || is_death(&event);
        let refusal = |event: &AgentEvent| match event {
            AgentEvent::Burst(report) => report.refused,
            _ => None,
        };
        let (new_death, new_refusal) = (is_death(&event), refusal(&event));
        let refused = new_refusal.or_else(|| self.pending.as_ref().and_then(refusal));
        // FEAGI repeats a refusal for age by itself
        let lasting = |refused: Option<(_, FrameError)>| refused.filter(|(_, error)| *error != FrameError::TooOld);
        let mut kept = merge(self.pending.take(), event);
        match &mut kept {
            AgentEvent::Burst(report) => {
                report.is_dead |= core::mem::take(&mut self.death_unsaid);
                report.refused = report.refused.or(self.refused_unsaid.take());
            }
            AgentEvent::Paused => {
                self.death_unsaid |= has_death;
                self.refused_unsaid = lasting(refused).or(self.refused_unsaid);
            }
            // What comes after a loss that still waits is said with a later burst
            AgentEvent::Lost(_) if !is_loss => {
                self.death_unsaid |= new_death;
                self.refused_unsaid = lasting(new_refusal).or(self.refused_unsaid);
            }
            // What was before is of no use to the program any more
            _ => (self.death_unsaid, self.refused_unsaid) = (false, None),
        }
        self.pending = Some(kept);
    }

    /// What there is to say without waiting and without connecting
    fn try_next_event(&mut self) -> Option<AgentEvent> {
        self.read_waiting();
        self.resend_if_due();
        self.send_empty_if_due();
        self.send_confirmation();
        self.pending.take()
    }

    fn is_attempting(&self) -> bool {
        self.node.as_ref().is_some_and(Node::is_asking)
    }

    /// Connects to the network if need be, and asks to register. An event only if that fails
    fn start_attempt(&mut self) -> Option<AgentEvent> {
        if let Err(error) = self.open_network() {
            return Some(self.not_connected(error));
        }
        self.stale_time = false;
        let node = self.node.as_mut().expect("the network was opened");
        // Old frames would take the room of the first new ones
        while FeagiChannelReceiver::try_recv_ref(node.brain_frames()).is_ok() {}
        let begun = node.begin(
            self.agent_uuid,
            self.agent_id.as_ref(),
            &self.requests,
            &StimulatedAreas::new(),
            self.state.link.motor_rate(),
            &self.description,
        );
        begun.err().map(|error| self.finish_attempt(Err(error)))
    }

    fn poll_attempt(&mut self) -> Option<AgentEvent> {
        let outcome = self.node.as_mut()?.poll()?;
        Some(self.finish_attempt(outcome))
    }

    fn finish_attempt(&mut self, outcome: Result<Registered, ConnectionError>) -> AgentEvent {
        match outcome {
            Ok(registered) => {
                self.groups = registered.registration.groups.clone();
                for unit in registered.registration.changed_motors.iter() {
                    self.changed_motors.insert(unit);
                }
                for unit in registered.registration.changed_sensors.iter() {
                    self.changed_sensors.insert(unit);
                }
                // Said again, so it is confirmed again when its time comes
                self.to_confirm.motors.remove(registered.registration.changed_motors);
                self.to_confirm.sensors.remove(registered.registration.changed_sensors);
                self.to_confirm.deleted_units = 0;
                // The brain adds these up until it heard that the program was told
                self.deleted_units = registered.registration.deleted_units;
                self.elsewhere_since = None;
                self.tell_connected = true;
                self.state.registered(registered, Instant::now());
                self.take_description();
                self.connected_event()
            }
            Err(error) => {
                // The network itself failed. A new node at the next attempt
                if matches!(error, ConnectionError::Worker(_) | ConnectionError::Channel(_)) {
                    self.node = None;
                }
                let is_elsewhere = matches!(error, ConnectionError::Refused(crate::feagi_agent_loop::registration::RegistrationRefusal::AgentElsewhere));
                let event = self.not_connected(error);
                if is_elsewhere {
                    self.give_up_if_elsewhere_for_long(Instant::now());
                } else {
                    self.elsewhere_since = None;
                }
                event
            }
        }
    }

    /// What the brain may stop saying once the program has `Connected`: all but what needs the permission to move first
    fn confirm_changes(&mut self) {
        let is_movable = |place: usize| self.state.units.get(place).is_some_and(UnitState::is_movable);
        let places = 0..self.requests.len();
        let has_moving = places.clone().any(is_movable);
        for (place, is_still) in places.map(|place| (place as u8, !is_movable(place))) {
            if is_still && self.changed_motors.contains(place) {
                self.to_confirm.motors.insert(place);
            }
        }
        if !has_moving {
            self.to_confirm.sensors.add(self.changed_sensors);
        }
        self.to_confirm.deleted_units = self.deleted_units;
        self.send_confirmation();
    }

    /// Tells the brain what is to be confirmed, without waiting. Called again until it took it
    fn send_confirmation(&mut self) {
        let to_confirm = &self.to_confirm;
        if (to_confirm.motors.is_empty() && to_confirm.sensors.is_empty() && to_confirm.deleted_units == 0) || !self.state.link.is_registered() {
            return;
        }
        let units = |set: UnitSet| {
            let places = (0u8..).zip(self.requests.iter()).filter(move |(place, _)| set.contains(*place));
            places.map(|(_, request)| (request.unit(), request.group())).collect()
        };
        let confirmed = ChangesConfirmed {
            agent_uuid: self.agent_uuid,
            motors: units(to_confirm.motors),
            sensors: units(to_confirm.sensors),
            deleted_units: to_confirm.deleted_units,
        };
        let Ok(body) = postcard::to_allocvec(&confirmed) else { return };
        let payload = [&ChangesConfirmed::START[..], &body].concat();
        if self.node.as_mut().is_some_and(|node| node.confirm(&payload)) {
            self.to_confirm = ToConfirm::default();
        }
    }

    /// If the brain took all that it is to be told
    #[cfg(test)]
    pub(crate) fn has_confirmed(&self) -> bool {
        self.to_confirm.motors.is_empty() && self.to_confirm.sensors.is_empty() && self.to_confirm.deleted_units == 0
    }

    fn connected_event(&self) -> AgentEvent {
        AgentEvent::Connected {
            groups: self.groups.clone(),
            changed_motors: self.changed_motors,
            changed_sensors: self.changed_sensors,
            deleted_units: self.deleted_units,
        }
    }

    /// The brain gives up a program it lost after the lease time. Still refused after that, another program really has
    /// this UUID, and taking turns with it would change the brain's areas each time
    fn give_up_if_elsewhere_for_long(&mut self, now: Instant) {
        let since = *self.elsewhere_since.get_or_insert(now);
        if now.saturating_duration_since(since) >= self.state.link.lease() + PAST_THE_LEASE {
            self.elsewhere_since = None;
            self.state.disconnect(None);
        }
    }

    /// If the agent no longer tries to connect by itself: another program has its UUID. [`Self::connect_again`] tries again
    pub fn has_stopped_connecting(&self) -> bool {
        !self.state.link.is_registered() && self.state.link.wake_at().is_none()
    }

    /// The names and servo steps that went with the registration. What [`Self::describe`] says later waits for the next one
    fn take_description(&mut self) {
        let mut names: Vec<Option<GivenName>> = vec![None; self.requests.len()];
        let mut steps = vec![DEFAULT_STEP; self.requests.len()];
        // Nothing is read only if nothing was said: what `describe` wrote can be read
        if let Ok(description) = Description::read(&self.description, 0, &self.requests) {
            for record in description.records() {
                if let DescriptionRecord::Unit(UnitDescription { unit, name, step }) = record {
                    names[usize::from(unit)] = name.and_then(|name| GivenName::new(name).ok());
                    steps[usize::from(unit)] = step.map_or(DEFAULT_STEP, |step| step.get());
                }
            }
        }
        self.state.set_names(names);
        self.state.set_steps(&steps);
    }

    fn not_connected(&mut self, error: ConnectionError) -> AgentEvent {
        self.state.attempt_failed(Instant::now());
        AgentEvent::NotConnected(error)
    }

    /// Like [`Self::disconnect`], without blocking the thread. Dropping the agent leaves too, without saying when it is done
    pub async fn disconnect_async(mut self) {
        self.state.disconnect(None);
        if let Some(node) = self.node.take() {
            node.disconnect_async().await;
        }
    }

    /// Leaves the network, and waits until that is done
    pub fn disconnect(mut self) {
        self.state.disconnect(None);
        if let Some(node) = self.node.take() {
            node.disconnect();
        }
    }
}

/// Longer than the lease before giving up an agent that is connected elsewhere, for the brain to have seen the loss
const PAST_THE_LEASE: Duration = Duration::from_secs(2);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feagi_agent_loop::registration::{test_uuid, AcceptedRegistration, RegistrationRefusal};
    use crate::feagi_agent_loop::keys::{brain_frame_keys, sensor_key};
    use crate::feagi_interop::node::feagi_node_id::FeagiNodeID;
    use core::task::{Context, Waker};
    use crate::basis::parallelism::feagi_channel::base_channels::base_channels::FeagiChannelTransmitter;
    use crate::basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
    use crate::feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
    use crate::feagi_interop::transport::zenoh::zenoh_worker_requests::{ZenohItem, ZenohSample};
    use crate::feagi_io_units::{MotorUnit, SensorUnit};

    #[test]
    fn a_death_in_a_burst_that_a_pause_covers_is_said_with_the_next() {
        let mut network = ZenohConfigurationBuilder::new();
        network.set_ws_client_target("127.0.0.1:1".parse().unwrap());
        let network = network.build().unwrap();
        let requests = [CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PositionalServo))];
        let mut agent = FeagiAgent::new(network, test_uuid("one"), None::<FeagiAgentIdentifier>, &requests, SafeStop::LeftToController).unwrap();
        let burst = |is_dead| {
            AgentEvent::Burst(BurstReport {
                burst: 1,
                newest_sensor_frame: None,
                refused: None,
                is_dead,
                burst_period_us: 10_000,
            })
        };
        agent.keep(burst(true));
        agent.keep(AgentEvent::Paused);
        assert!(matches!(agent.pending.take(), Some(AgentEvent::Paused)));
        agent.keep(burst(false));
        assert!(matches!(agent.pending.take(), Some(AgentEvent::Burst(report)) if report.is_dead));
        agent.keep(burst(false));
        assert!(matches!(agent.pending.take(), Some(AgentEvent::Burst(report)) if !report.is_dead));
        // A death in a burst read after a loss that the program hasn't taken yet
        agent.keep(AgentEvent::Lost(LostReason::Silence));
        agent.keep(burst(true));
        assert!(matches!(agent.pending.take(), Some(AgentEvent::Lost(_))));
        agent.keep(burst(false));
        assert!(matches!(agent.pending.take(), Some(AgentEvent::Burst(report)) if report.is_dead));
    }

    #[test]
    fn a_pause_keeps_a_refusal_for_the_next_burst_and_a_loss_does_not() {
        let mut network = ZenohConfigurationBuilder::new();
        network.set_ws_client_target("127.0.0.1:1".parse().unwrap());
        let network = network.build().unwrap();
        let requests = [CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::MidiOutput))];
        let mut agent = FeagiAgent::new(network, test_uuid("one"), None::<FeagiAgentIdentifier>, &requests, SafeStop::LeftToController).unwrap();
        let refused = Some((3, FrameError::WrongVersion));
        let burst = |refused| {
            AgentEvent::Burst(BurstReport {
                burst: 1,
                newest_sensor_frame: None,
                refused,
                is_dead: false,
                burst_period_us: 10_000,
            })
        };
        // The refusal before the pause, and after it in the same look
        for (first, second) in [(burst(refused), AgentEvent::Paused), (AgentEvent::Paused, burst(refused))] {
            agent.keep(first);
            agent.keep(second);
            assert!(matches!(agent.pending.take(), Some(AgentEvent::Paused)));
            agent.keep(burst(None));
            assert!(matches!(agent.pending.take(), Some(AgentEvent::Burst(report)) if report.refused == refused));
        }
        agent.keep(burst(Some((4, FrameError::TooOld))));
        agent.keep(AgentEvent::Paused);
        assert!(matches!(agent.pending.take(), Some(AgentEvent::Paused)));
        agent.keep(burst(None));
        assert!(matches!(agent.pending.take(), Some(AgentEvent::Burst(report)) if report.refused.is_none()));
        agent.keep(burst(refused));
        agent.keep(AgentEvent::Paused);
        agent.keep(AgentEvent::Lost(LostReason::Silence));
        assert!(matches!(agent.pending.take(), Some(AgentEvent::Lost(_))));
        agent.keep(burst(None));
        assert!(matches!(agent.pending.take(), Some(AgentEvent::Burst(report)) if report.refused.is_none()));
        // A refusal of a burst read after a loss that the program hasn't taken yet
        agent.keep(AgentEvent::Lost(LostReason::Silence));
        agent.keep(burst(refused));
        assert!(matches!(agent.pending.take(), Some(AgentEvent::Lost(_))));
        agent.keep(burst(None));
        assert!(matches!(agent.pending.take(), Some(AgentEvent::Burst(report)) if report.refused == refused));
        agent.keep(AgentEvent::Lost(LostReason::Silence));
        agent.keep(burst(Some((4, FrameError::TooOld))));
        assert!(matches!(agent.pending.take(), Some(AgentEvent::Lost(_))));
        agent.keep(burst(None));
        assert!(matches!(agent.pending.take(), Some(AgentEvent::Burst(report)) if report.refused.is_none()));
    }

    /// [`FeagiAgent::next_event_async`] drops its wait for a frame when the sleep ends first
    #[test]
    fn a_dropped_wait_for_a_frame_loses_none() {
        let (frames, received) = FeagiChannelAllocBuilder::<ZenohItem<ZenohSample>>::create_channels(2);
        let mut context = Context::from_waker(Waker::noop());
        for sent_before_the_drop in [false, true] {
            let send = || {
                let sample = ZenohSample {
                    key: String::new(),
                    came: std::time::Instant::now(),
                    payload: vec![u8::from(sent_before_the_drop)],
                };
                FeagiChannelTransmitter::try_send(&frames, ZenohItem(Some(sample))).ok().expect("room");
            };
            {
                let mut wait = pin!(FeagiChannelReceiver::async_recv_ref(&received));
                assert!(wait.as_mut().poll(&mut context).is_pending());
                if sent_before_the_drop {
                    send();
                }
            }
            if !sent_before_the_drop {
                send();
            }
            let item = FeagiChannelReceiver::try_recv_ref(&received).ok().expect("the frame is still there");
            let sample = item.0.as_ref().expect("a sample");
            assert_eq!(sample.payload, [u8::from(sent_before_the_drop)]);
        }
    }

    /// A program that didn't look for a while still hears that it has to allow motion again
    #[test]
    fn the_end_of_a_registration_is_said_instead_of_the_silence_before_it() {
        let lost = |reason| AgentEvent::Lost(reason);
        let kept = merge(Some(lost(LostReason::Silence)), lost(LostReason::RegistrationEnded));
        assert!(matches!(kept, AgentEvent::Lost(LostReason::RegistrationEnded)));
        let kept = merge(Some(kept), AgentEvent::Paused);
        assert!(matches!(kept, AgentEvent::Lost(LostReason::RegistrationEnded)));
    }

    #[test]
    fn connected_says_what_the_brain_changed_and_an_agent_elsewhere_is_tried_again() {
        let mut network = ZenohConfigurationBuilder::new();
        network.set_ws_server_bind("127.0.0.1:0".parse().unwrap());
        let requests = [CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PositionalServo))];
        let mut agent = FeagiAgent::new(network.build().unwrap(), test_uuid("says"), None, &requests, SafeStop::LeftToController).unwrap();
        let elsewhere = ConnectionError::Refused(RegistrationRefusal::AgentElsewhere);
        assert!(matches!(agent.finish_attempt(Err(elsewhere)), AgentEvent::NotConnected(_)));
        assert!(agent.state.attempt_is_due(Instant::now() + Duration::from_secs(1)));
        // Only for a lease and a little: then another program has the UUID
        let lease = agent.state.link.lease();
        agent.give_up_if_elsewhere_for_long(Instant::now() + lease);
        assert!(!agent.has_stopped_connecting());
        agent.give_up_if_elsewhere_for_long(Instant::now() + lease + PAST_THE_LEASE);
        assert!(agent.has_stopped_connecting());
        agent.connect_again();
        assert!(!agent.has_stopped_connecting());

        let mut changed = UnitSet::default();
        changed.insert(0);
        let node = FeagiNodeID::new_random();
        let registration = AcceptedRegistration {
            units_apart: Default::default(),
            changed_sensors: Default::default(),
            session: core::num::NonZeroU32::MIN,
            time_ms: 0,
            areas: Default::default(),
            stimulated_areas: Default::default(),
            has_death_signal: false,
            skipped_kinds: 0,
            groups: heapless::Vec::from_slice(&[3]).unwrap(),
            changed_motors: changed,
            deleted_units: 0,
        };
        let registered = Registered { sensor_key: sensor_key(node, node), brain_keys: brain_frame_keys(node, node), registration };
        let event = agent.finish_attempt(Ok(registered));
        assert!(
            matches!(&event, AgentEvent::Connected { groups, changed_motors, .. } if groups[..] == [3] && *changed_motors == changed),
            "{event:?}"
        );
        assert!(!agent.may_move());
    }

    #[test]
    fn changed_motors_and_connected_stay_until_the_program_saw_them() {
        let mut network = ZenohConfigurationBuilder::new();
        network.set_ws_server_bind("127.0.0.1:0".parse().unwrap());
        let requests = [CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PositionalServo))];
        let mut agent = FeagiAgent::new(network.build().unwrap(), test_uuid("unsaid"), None, &requests, SafeStop::LeftToController).unwrap();
        let node = FeagiNodeID::new_random();
        let registered = |changed_motors| Registered {
            sensor_key: sensor_key(node, node),
            brain_keys: brain_frame_keys(node, node),
            registration: AcceptedRegistration {
                units_apart: Default::default(),
                changed_sensors: Default::default(),
                session: core::num::NonZeroU32::MIN,
                time_ms: 0,
                areas: Default::default(),
                stimulated_areas: Default::default(),
                has_death_signal: false,
                skipped_kinds: 0,
                groups: heapless::Vec::from_slice(&[3]).unwrap(),
                changed_motors,
                deleted_units: 0,
            },
        };
        let mut changed = UnitSet::default();
        changed.insert(0);
        // As when it comes while a value is waited for, and then again with nothing new
        agent.finish_attempt(Ok(registered(changed)));
        agent.finish_attempt(Ok(registered(UnitSet::default())));
        assert!(!agent.allow_motion(), "the program didn't hear of it");
        let event = agent.next_event(Duration::ZERO);
        assert!(matches!(event, AgentEvent::Connected { changed_motors, .. } if changed_motors == changed), "{event:?}");
        assert_eq!(agent.changed_motors(), changed, "kept until motion is allowed");
        // Refused for the brain's missing time, or allowed: only an allowed one forgets them
        assert_eq!(agent.allow_motion(), agent.changed_motors() == UnitSet::default());
    }

    #[test]
    fn after_the_network_ended_the_next_attempt_connects_to_it_again() {
        // Listens and finds nobody, so no other program is needed
        let mut network = ZenohConfigurationBuilder::new();
        network.set_ws_server_bind("127.0.0.1:0".parse().unwrap());
        let id = FeagiAgentIdentifier::try_new("alone").unwrap();
        let requests = [CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PositionalServo))];
        let mut agent = FeagiAgent::new(network.build().unwrap(), test_uuid("one"), id, &requests, SafeStop::LeftToController).unwrap();
        agent.open_network().expect("the network");
        agent.node.as_mut().expect("a node").end_worker();

        let wait = Duration::from_secs(10);
        let ended = agent.next_event(wait);
        assert!(
            matches!(ended, AgentEvent::NotConnected(ConnectionError::Worker(_) | ConnectionError::Channel(_))),
            "{ended:?}"
        );
        assert!(agent.node.is_none());
        let again = agent.next_event(wait);
        assert!(matches!(again, AgentEvent::NotConnected(ConnectionError::NoBrainFound)), "{again:?}");
        assert!(agent.node.is_some());
        agent.disconnect();
    }

    #[test]
    fn values_sized_by_the_shape_are_accepted() {
        let requests = [
            CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Proximity)),
            CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PositionalServo)),
        ];
        let mut network = ZenohConfigurationBuilder::new();
        network.set_ws_client_target("127.0.0.1:1".parse().unwrap()); // Never connected to
        let network = network.build().unwrap();
        let id = FeagiAgentIdentifier::try_new("shapes").unwrap();
        let mut agent = FeagiAgent::new(network, test_uuid("one"), id, &requests, SafeStop::LeftToController).unwrap();
        let Some(ValueShape::Numbers { values, .. }) = agent.sensor_shape(0, 0) else {
            panic!("a sensor has numbers")
        };
        assert!(agent.set_sensor(0, 0, 0, &vec![0.0; values.count() as usize]).is_ok());
        assert!(matches!(agent.motor_shape(1, 0), Some(ValueShape::Servo { channels: 1 })));
        assert_eq!(agent.motor_shape(1, agent.area_count(1).unwrap()), None);
        assert_eq!(agent.sensor_shape(1, 0), None);
    }

    #[test]
    fn a_sound_sensor_takes_a_spectrum_and_refuses_one_that_is_not_a_number() {
        let audio = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::AudioInput))
            .with_channel_size(0, [2, 4, 1])
            .expect("an area");
        let mut agent = sensor_agent(audio);
        assert_eq!(agent.sensor_shape(0, 0), Some(ValueShape::Spectrum { channels: 1, columns: 2, phase_steps: 4 }));
        let column = |magnitude, phase_step| SpectrumColumn { magnitude, phase_step };
        agent.set_sensor_spectrum(0, 0, 0, &[column(0.0, 0), column(0.5, 3)]).unwrap();
        assert_eq!(sent_voxels(&agent), [([1, 3, 0], 0.5)]);
        for wrong in [[column(f32::NAN, 0); 2], [column(0.5, 4); 2]] {
            assert!(matches!(agent.set_sensor_spectrum(0, 0, 0, &wrong), Err(FeagiAgentError::Value(_))));
        }
        assert_eq!(sent_voxels(&agent).len(), 1);
        assert_eq!(agent.set_sensor(0, 0, 0, &[0.5]), Err(FeagiAgentError::OtherKindOfSensor));
    }

    #[test]
    fn a_rotary_motor_takes_a_stop_time_from_0_2_to_2_seconds() {
        let wheel = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::RotaryMotor));
        let mut agent = sensor_agent(wheel);
        for milliseconds in [200, 2000] {
            assert_eq!(agent.set_rotary_stop_time(0, Duration::from_millis(milliseconds)), Ok(()));
        }
        for milliseconds in [0, 199, 2001] {
            let refused = agent.set_rotary_stop_time(0, Duration::from_millis(milliseconds));
            assert_eq!(refused, Err(FeagiAgentError::RotaryStopTimeRefused));
        }
        for other in [
            wheel.with_frames(Frames::Incremental),
            CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PositionalServo)),
        ] {
            assert_eq!(
                sensor_agent(other).set_rotary_stop_time(0, Duration::from_secs(1)),
                Err(FeagiAgentError::NoSuchRotaryMotor)
            );
        }
    }

    /// An agent with one sensor that is never connected
    fn sensor_agent(sensor: CorticalUnitSpawnRequest) -> FeagiAgent {
        let mut network = ZenohConfigurationBuilder::new();
        network.set_ws_client_target("127.0.0.1:1".parse().unwrap());
        FeagiAgent::new(network.build().unwrap(), test_uuid("one"), None::<FeagiAgentIdentifier>, &[sensor], SafeStop::LeftToController).unwrap()
    }

    /// The place and strength of what channel 0 of the sensor sends
    fn sent_voxels(agent: &FeagiAgent) -> Vec<([u32; 3], f32)> {
        let UnitState::Sensor { areas, .. } = &agent.state.units[0] else { panic!("a sensor") };
        areas[0].channels[0].iter().map(|voxel| (voxel.xyz(), voxel.strength_value())).collect()
    }

    #[test]
    fn a_text_sensor_takes_a_token_that_fits() {
        let text = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::TextInput))
            .with_channel_size(0, [1, 1, 4])
            .expect("an area");
        let mut agent = sensor_agent(text);
        assert_eq!(agent.sensor_shape(0, 0), Some(ValueShape::Token { channels: 1, depth: 4 }));
        agent.set_sensor_token(0, 0, 0, 4).unwrap();
        assert_eq!(sent_voxels(&agent), [([0, 0, 1], 1.0), ([0, 0, 3], 1.0)]);
        assert!(matches!(agent.set_sensor_token(0, 0, 0, 15), Err(FeagiAgentError::Value(_))));
        assert_eq!(sent_voxels(&agent).len(), 2);
        assert_eq!(agent.set_sensor(0, 0, 0, &[0.5]), Err(FeagiAgentError::OtherKindOfSensor));
    }

    #[test]
    fn an_on_off_sensor_sends_on_and_off() {
        let mut agent = sensor_agent(CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::DigitalGpio)));
        assert_eq!(agent.sensor_shape(0, 0), Some(ValueShape::OnOff { channels: 1 }));
        for (on, strength) in [(true, 1.0), (false, 0.0)] {
            agent.set_sensor_on(0, 0, 0, on).unwrap();
            assert_eq!(sent_voxels(&agent), [([0, 0, 0], strength)]);
        }
        assert_eq!(agent.set_sensor(0, 0, 0, &[0.5]), Err(FeagiAgentError::OtherKindOfSensor));
    }

    #[test]
    fn an_on_off_sensor_of_changes_is_not_taken() {
        let changes = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::DigitalGpio)).with_frames(Frames::Incremental);
        assert!(matches!(UnitState::new(0, &changes), Err(FeagiAgentError::NotSupportedYet { unit: 0 })));
    }

    /// The pointer form with one column names a speed. It must not be read as a place
    #[test]
    fn a_pointer_is_taken_with_three_places_or_pushes_and_not_with_one_column() {
        let pointer = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::SpatialPointer));
        assert!(UnitState::new(0, &pointer).is_ok());
        assert!(UnitState::new(0, &pointer.with_frames(Frames::Incremental)).is_ok());
        let narrow = pointer.with_channel_size(0, [1, 1, 10]).expect("an area");
        assert!(matches!(UnitState::new(0, &narrow), Err(FeagiAgentError::NotSupportedYet { unit: 0 })));
    }

    /// Areas read one by one share one list of the channels that fired. With a second area, the silent one would pass
    /// for new, so a unit like that needs a list per area first. Servo and MIDI read their areas together
    #[test]
    fn no_motor_read_area_by_area_has_a_second_area() {
        for unit in MotorUnit::ALL {
            let request = CorticalUnitSpawnRequest::new(Unit::Motor(*unit));
            match UnitState::new(0, &request) {
                Ok(UnitState::Percentages { motors, .. }) => assert_eq!(motors.len(), 1, "{unit:?}"),
                Ok(UnitState::Grids { motors, .. }) => assert_eq!(motors.len(), 1, "{unit:?}"),
                _ => {}
            }
        }
    }
}
