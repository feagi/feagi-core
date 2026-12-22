//! The agent side: gives sensor values to a brain and gets motor values back. Finds a brain by itself, and registers
//! again whenever the connection was lost
//!
//! Nothing runs in the background. [`FeagiAgent::next_event`] does all the work, so it has to be called often

use crate::connection::{Connection, ConnectionError};
use crate::frames::{place_of, BrainHeader, BrainState, FrameAreas, FrameError, FrameWriter, SensorHeader, SENSOR_HEADER_BYTES};
use crate::registration::{check_units, AcceptedRegistration, FeagiAgentIdentifier, StimulatedAreas, UnitsError, MAX_UNITS_OF_AGENT};
use crate::registry::is_newer;
use crate::safe_stop::SafeStop;
use core::time::Duration;
use feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfiguration;
use feagi_io_units::{AreaCoder, CoderError, Column, CorticalUnitSpawnRequest, PercentageLayout, ServoLayout, ServoState, Unit, UnitCoder, Voxel};
use std::time::Instant;

/// How long [`FeagiAgent::next_event`] sleeps between looking for a brain frame
const POLL_INTERVAL: Duration = Duration::from_micros(500);

/// The connection is silent after this many bursts without a brain frame, but not before [`MIN_SILENCE`]
const SILENT_AFTER_BURSTS: u32 = 5;
const MIN_SILENCE: Duration = Duration::from_millis(250);

/// For the first brain frame, as only it says how long a burst takes
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a silent connection is kept, in case the brain was only busy
const KEPT_WHILE_SILENT: Duration = Duration::from_secs(2);

const TIME_BETWEEN_ATTEMPTS: Duration = Duration::from_millis(250);

/// [`FeagiAgent::send_confirmed`] sends a value again after this many bursts without it being used
const SEND_AGAIN_AFTER_BURSTS: u32 = 5;

//region Events

#[allow(clippy::large_enum_variant)] // Given one at a time
#[derive(Debug)]
pub enum AgentEvent {
    /// Nothing happened within the time to wait
    Nothing,
    /// Registered with a brain
    Connected,
    /// Could not register. Is tried again by itself
    NotConnected(ConnectionError),
    /// A burst ran, and the motor values are those after it
    Burst(BurstReport),
    /// No bursts run, and the motor values won't change until they do. Given once
    Paused,
    /// No motor values come any more. Given once, whatever happens next. Until `Connected` or the next `Burst`,
    /// nobody controls the motors
    Lost(LostReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BurstReport {
    /// Only tells bursts apart. Wraps around
    pub burst: u32,
    /// The newest sensor frame that was used in this burst or before, as given by [`FeagiAgent::send`]
    pub newest_sensor_frame: Option<u32>,
    /// A sensor frame the brain refused since the last report
    pub refused: Option<(u32, FrameError)>,
    /// The Death area fired in this burst. Only for an agent with a motor
    pub is_dead: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LostReason {
    /// The brain is gone, stuck, or can't be reached
    Silence,
    /// The brain stops
    BrainStopping,
    /// The areas of the brain were replaced. This agent registers again by itself, and is refused if its own are gone
    AreasChanged,
    /// Another agent registered under the same name. This one stays away until [`FeagiAgent::connect_again`], as
    /// both would replace each other for good otherwise
    Replaced,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FeagiAgentError {
    #[error(transparent)]
    Units(#[from] UnitsError),
    #[error("An agent can have up to {MAX_UNITS_OF_AGENT} units")]
    TooManyUnits,
    #[error("Unit {unit} is of a kind agents can't handle yet")]
    NotSupportedYet { unit: u8 },
    #[error("The agent has no such sensor")]
    NoSuchSensor,
    #[error("The value can't be sent: {0:?}")]
    Value(CoderError),
}

/// Why a value that had to arrive did not
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NotConfirmed {
    #[error("The connection was lost")]
    Lost(LostReason),
    #[error("The brain did not use the value in time")]
    TimedOut,
}

//endregion

//region Units

struct SensorArea {
    layout: PercentageLayout,
    size: [u32; 3],
    /// What each channel sent last. Sent again whenever another channel of the unit gets a new value, as brains
    /// only keep what came last
    channels: Vec<Vec<Voxel>>,
    number: Option<u16>,
}

struct MotorArea {
    size: [u32; 3],
    number: Option<u16>,
    /// Of the last burst
    voxels: Vec<Voxel>,
}

struct PercentageMotor {
    layout: PercentageLayout,
    values: Vec<f32>,
}

enum UnitState {
    Sensor {
        areas: Vec<SensorArea>,
        has_new: bool,
    },
    Percentages {
        areas: Vec<MotorArea>,
        motors: Vec<PercentageMotor>,
        changed: Vec<bool>,
        scratch: Vec<Column>,
    },
    Servo {
        areas: Vec<MotorArea>,
        layout: ServoLayout,
        states: Vec<ServoState>,
        changed: Vec<bool>,
        scratch: Vec<Column>,
    },
}

impl UnitState {
    fn new(unit: u8, request: &CorticalUnitSpawnRequest) -> Result<Self, FeagiAgentError> {
        let not_supported = FeagiAgentError::NotSupportedYet { unit };
        let checked = request.check().map_err(|reason| UnitsError::Unit { unit, reason })?;
        let coder = checked.coder().map_err(|_| not_supported)?;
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
        match (request.unit(), coder) {
            (Unit::Sensor(_), UnitCoder::Areas(coders)) => {
                let areas = coders
                    .iter()
                    .zip(&sizes)
                    .map(|(coder, size)| match coder {
                        AreaCoder::Percentage(layout) => Ok(SensorArea {
                            layout: *layout,
                            size: *size,
                            channels: vec![Vec::new(); channels],
                            number: None,
                        }),
                        _ => Err(not_supported),
                    })
                    .collect::<Result<_, _>>()?;
                Ok(Self::Sensor { areas, has_new: false })
            }
            (Unit::Motor(_), UnitCoder::Areas(coders)) => {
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
                Ok(Self::Percentages {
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
                changed: vec![false; channels],
                scratch,
            }),
            _ => Err(not_supported),
        }
    }

    fn set_area_number(&mut self, area: u8, number: u16) {
        let area = usize::from(area);
        let slot = match self {
            Self::Sensor { areas, .. } => areas.get_mut(area).map(|area| &mut area.number),
            Self::Percentages { areas, .. } | Self::Servo { areas, .. } => areas.get_mut(area).map(|area| &mut area.number),
        };
        if let Some(slot) = slot {
            *slot = Some(number);
        }
    }

    /// Takes over what fired in a burst. An area that isn't in the frame was silent
    fn read_burst(&mut self, frame: FrameAreas<'_>) {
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
            } => {
                read_voxels(areas);
                changed.fill(false);
                for (area, motor) in areas.iter().zip(motors) {
                    motor
                        .layout
                        .decode(area.voxels.iter(), scratch, &mut motor.values, changed)
                        .expect("the buffers were made for this layout");
                }
            }
            Self::Servo {
                areas,
                layout,
                states,
                changed,
                scratch,
            } => {
                read_voxels(areas);
                changed.fill(false);
                let voxels = |area: usize| areas.get(area).map_or(&[][..], |area| &area.voxels).iter();
                layout
                    .decode(voxels(0), voxels(1), voxels(2), scratch, states, changed)
                    .expect("the buffers were made for this layout");
            }
        }
    }
}

//endregion

pub struct FeagiAgent {
    zenoh_config: ZenohConfiguration,
    agent_id: FeagiAgentIdentifier,
    requests: heapless::Vec<CorticalUnitSpawnRequest, MAX_UNITS_OF_AGENT>,
    units: Vec<UnitState>,
    link: Link,
    last_sequence: u32,
    frame_buffer: Vec<u8>,
    motor_rate_hz: Option<f32>,
    /// The number of the Death area in the frames of this registration
    death_number: Option<u16>,
}

#[allow(clippy::large_enum_variant)] // There is one per agent
enum Link {
    /// Tries again from then on, or never
    Down { next_attempt: Option<Instant> },
    Up {
        connection: Connection,
        last_frame: Instant,
        silent_after: Duration,
        told: Told,
    },
}

/// What was last said about a connection
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Told {
    Running,
    Paused,
    Silent,
}

impl FeagiAgent {
    /// Connects to the first brain it finds, the first time [`Self::next_event`] is called. `safe_stop` says who brings the
    /// body to a safe state when no brain controls it
    pub fn new(
        zenoh_config: ZenohConfiguration,
        agent_id: FeagiAgentIdentifier,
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
        Ok(Self {
            zenoh_config,
            agent_id,
            requests,
            units,
            link: Link::Down {
                next_attempt: Some(Instant::now()),
            },
            last_sequence: 0,
            frame_buffer: vec![0; max_bytes],
            motor_rate_hz: None,
            death_number: None,
        })
    }

    pub fn is_connected(&self) -> bool {
        matches!(
            self.link,
            Link::Up {
                told: Told::Running | Told::Paused,
                ..
            }
        )
    }

    /// Ends the wait after [`LostReason::Replaced`]. This agent then replaces the other one
    pub fn connect_again(&mut self) {
        if let Link::Down {
            next_attempt: next_attempt @ None,
        } = &mut self.link
        {
            *next_attempt = Some(Instant::now());
        }
    }

    /// Asks for this many brain frames per second instead of one after every burst, from the next registration on. The brain
    /// refuses more than its burst rate
    pub fn set_motor_rate(&mut self, motor_rate_hz: Option<f32>) {
        self.motor_rate_hz = motor_rate_hz;
    }

    //region Sensors

    /// Keeps the values of a channel for the next [`Self::send`]. `unit` is the place of the unit in the list the agent
    /// was made with
    pub fn set_sensor(&mut self, unit: usize, area: usize, channel: u16, values: &[f32]) -> Result<(), FeagiAgentError> {
        let Some(UnitState::Sensor { areas, has_new }) = self.units.get_mut(unit) else {
            return Err(FeagiAgentError::NoSuchSensor);
        };
        let area = areas.get_mut(area).ok_or(FeagiAgentError::NoSuchSensor)?;
        let voxels = area.channels.get_mut(usize::from(channel)).ok_or(FeagiAgentError::NoSuchSensor)?;
        let mut encoded = Vec::with_capacity(voxels.len());
        let encoding = area.layout.encode(channel, values, |voxel| {
            encoded.push(voxel);
            Ok(())
        });
        encoding.map_err(FeagiAgentError::Value)?;
        *voxels = encoded;
        *has_new = true;
        Ok(())
    }

    /// Sends the units that got a new value since the last time, with the last values of all their channels. Gives the
    /// number of the frame, or None without a connection, which drops the values
    pub fn send(&mut self) -> Option<u32> {
        let has_new = |unit: &UnitState| matches!(unit, UnitState::Sensor { has_new: true, .. });
        if !self.units.iter().any(has_new) {
            return None;
        }
        let Link::Up { connection, .. } = &self.link else {
            self.forget_new_values();
            return None;
        };

        // 0 means "no frame"
        let sequence = self.last_sequence.checked_add(1).unwrap_or(1);
        self.last_sequence = sequence;
        let header = SensorHeader {
            session: connection.registration().session.get(),
            sequence,
        };
        let mut writer = FrameWriter::new_sensor(&mut self.frame_buffer, header).expect("the buffer fits all areas");
        for unit in self.units.iter().filter(|unit| has_new(unit)) {
            let UnitState::Sensor { areas, .. } = unit else { continue };
            for area in areas {
                let Some(number) = area.number else { continue };
                writer.start_area(number).expect("the buffer fits all areas");
                for voxel in area.channels.iter().flatten() {
                    let place = place_of(voxel.xyz(), area.size).expect("coders stay inside of their area");
                    writer.write_voxel(place, voxel.strength_value()).expect("the buffer fits all areas");
                }
            }
        }
        connection.send_sensor_frame(writer.finish());
        self.forget_new_values();
        Some(sequence)
    }

    fn forget_new_values(&mut self) {
        for unit in &mut self.units {
            if let UnitState::Sensor { has_new, .. } = unit {
                *has_new = false;
            }
        }
    }

    /// Sends new values like [`Self::send`], waits until a burst used them, and sends them again if none did. The motor
    /// values are those after that burst. For values of which none may be lost
    pub fn send_confirmed(&mut self, timeout: Duration) -> Result<BurstReport, NotConfirmed> {
        let end = Instant::now() + timeout;
        let mut bursts_waited = 0;
        let mut sent = self.send();
        loop {
            let remaining = end.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(NotConfirmed::TimedOut);
            }
            match self.next_event(remaining) {
                AgentEvent::Burst(report) => {
                    if let (Some(sent), Some(used)) = (sent, report.newest_sensor_frame) {
                        if used == sent || is_newer(used, sent) {
                            return Ok(report);
                        }
                    }
                    bursts_waited += 1;
                }
                AgentEvent::Connected => bursts_waited = SEND_AGAIN_AFTER_BURSTS,
                AgentEvent::Lost(reason) => return Err(NotConfirmed::Lost(reason)),
                AgentEvent::Nothing | AgentEvent::NotConnected(_) | AgentEvent::Paused => {}
            }
            if bursts_waited >= SEND_AGAIN_AFTER_BURSTS {
                bursts_waited = 0;
                for unit in &mut self.units {
                    if let UnitState::Sensor { areas, has_new } = unit {
                        *has_new = areas.iter().flat_map(|area| &area.channels).any(|voxels| !voxels.is_empty());
                    }
                }
                sent = self.send();
            }
        }
    }

    //endregion

    //region Motors

    /// The values of all channels of an area, if the unit is a motor other than a servo
    pub fn motor_values(&self, unit: usize, area: usize) -> Option<&[f32]> {
        match self.units.get(unit)? {
            UnitState::Percentages { motors, .. } => Some(&motors.get(area)?.values),
            _ => None,
        }
    }

    /// One per channel, if the unit is a servo
    pub fn servo_states(&self, unit: usize) -> Option<&[ServoState]> {
        match self.units.get(unit)? {
            UnitState::Servo { states, .. } => Some(states),
            _ => None,
        }
    }

    /// Which channels of a motor got something in the last burst
    pub fn changed_channels(&self, unit: usize) -> Option<&[bool]> {
        match self.units.get(unit)? {
            UnitState::Percentages { changed, .. } | UnitState::Servo { changed, .. } => Some(changed),
            UnitState::Sensor { .. } => None,
        }
    }

    //endregion

    /// Waits for the next thing to happen, for about as long as `wait`. An attempt to connect can take some
    /// seconds longer
    pub fn next_event(&mut self, wait: Duration) -> AgentEvent {
        let end = Instant::now() + wait;
        loop {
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

    fn try_next_event(&mut self) -> Option<AgentEvent> {
        let now = Instant::now();
        let Link::Up {
            connection,
            last_frame,
            silent_after,
            told,
        } = &mut self.link
        else {
            return self.try_connect(now);
        };

        let units = &mut self.units;
        let death_number = self.death_number;
        let read = connection.read_next(|header, areas| {
            let mut is_dead = false;
            if header.state == BrainState::Running {
                units.iter_mut().for_each(|unit| unit.read_burst(areas.clone()));
                // Areas that didn't fire are not in a frame
                is_dead = areas.clone().any(|area| Some(area.number) == death_number);
            }
            (header, is_dead)
        });
        match read {
            Ok(Some((header, is_dead))) => {
                *last_frame = now;
                *silent_after = silence_of(&header, self.motor_rate_hz);
                match header.state {
                    BrainState::Running => {
                        *told = Told::Running;
                        Some(AgentEvent::Burst(BurstReport {
                            burst: header.burst,
                            newest_sensor_frame: header.newest_sensor_frame,
                            refused: header.refused,
                            is_dead,
                        }))
                    }
                    BrainState::Replaced => Some(self.lose(LostReason::Replaced)),
                    BrainState::Stopping => Some(self.lose(LostReason::BrainStopping)),
                    BrainState::AreasChanged => Some(self.lose(LostReason::AreasChanged)),
                    BrainState::Paused | BrainState::Unknown => {
                        (core::mem::replace(told, Told::Paused) != Told::Paused).then_some(AgentEvent::Paused)
                    }
                }
            }
            Ok(None) => {
                let silence = now.saturating_duration_since(*last_frame);
                if *told != Told::Silent && silence >= *silent_after {
                    *told = Told::Silent;
                    return Some(AgentEvent::Lost(LostReason::Silence));
                }
                if *told == Told::Silent && silence >= *silent_after + KEPT_WHILE_SILENT {
                    self.disconnect(Some(now));
                }
                None
            }
            Err(_) => {
                let was_told = *told == Told::Silent;
                let event = self.lose(LostReason::Silence);
                (!was_told).then_some(event)
            }
        }
    }

    fn try_connect(&mut self, now: Instant) -> Option<AgentEvent> {
        if !matches!(self.link, Link::Down { next_attempt: Some(at) } if now >= at) {
            return None;
        }
        match Connection::open_with_motor_rate(
            self.zenoh_config.clone(),
            &self.agent_id,
            &self.requests,
            &StimulatedAreas::new(),
            self.motor_rate_hz,
        ) {
            Ok(connection) => {
                self.take_over(connection.registration().clone());
                self.link = Link::Up {
                    connection,
                    last_frame: Instant::now(),
                    silent_after: FIRST_FRAME_TIMEOUT,
                    told: Told::Running,
                };
                Some(AgentEvent::Connected)
            }
            Err(error) => {
                self.link = Link::Down {
                    next_attempt: Some(Instant::now() + TIME_BETWEEN_ATTEMPTS),
                };
                Some(AgentEvent::NotConnected(error))
            }
        }
    }

    fn take_over(&mut self, registration: AcceptedRegistration) {
        self.death_number = registration.number_of_death_signal();
        for (number, area) in registration.areas.iter().enumerate() {
            if let Some(unit) = self.units.get_mut(usize::from(area.unit)) {
                unit.set_area_number(area.area, number as u16);
            }
        }
    }

    fn lose(&mut self, reason: LostReason) -> AgentEvent {
        self.disconnect((reason != LostReason::Replaced).then(Instant::now));
        AgentEvent::Lost(reason)
    }

    fn disconnect(&mut self, next_attempt: Option<Instant>) {
        if let Link::Up { connection, .. } = core::mem::replace(&mut self.link, Link::Down { next_attempt }) {
            connection.close();
        }
    }

    /// Leaves the network, and waits until that is done
    pub fn stop(mut self) {
        self.disconnect(None);
    }
}

fn silence_of(header: &BrainHeader, motor_rate_hz: Option<f32>) -> Duration {
    let between_bursts = Duration::from_micros(u64::from(header.microseconds_between_bursts));
    // With a lower rate, frames are further apart than bursts
    let between_frames = motor_rate_hz.and_then(|rate| Duration::try_from_secs_f32(rate.recip()).ok());
    let between = between_frames.map_or(between_bursts, |between| between.max(between_bursts));
    between.saturating_mul(SILENT_AFTER_BURSTS).max(MIN_SILENCE)
}
