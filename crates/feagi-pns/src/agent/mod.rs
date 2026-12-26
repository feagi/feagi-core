//! The agent side: sends sensor values, gets motor values, finds a brain and re-registers after a lost connection.
//! Nothing runs in the background: call [`FeagiAgent::next_event`] often.

mod motors;
mod sensors;
pub use sensors::ValueShape;

use crate::connection::{Connection, ConnectionError};
use crate::description::{write_description, DescriptionRecord, WriteDescriptionError, MAX_DESCRIBED_REGISTRATION_BYTES};
use crate::frames::{BrainHeader, BrainState, FrameError, SENSOR_HEADER_BYTES};
use crate::motor_gate::{MotorGate, Slot};
use crate::registration::{check_units, AcceptedRegistration, FeagiAgentIdentifier, StimulatedAreas, UnitsError, MAX_UNITS_OF_AGENT};
use crate::safe_stop::SafeStop;
use core::time::Duration;
use feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfiguration;
use feagi_io_units::{AreaCoder, CoderError, Column, CorticalUnitSpawnRequest, Frames, ServoLayout, ServoState, Unit, UnitCoder};
use motors::{GridMotor, MotorArea, PercentageMotor};
use sensors::{SensorArea, SensorLayout};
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
    /// The time between bursts, as the brain reports it
    pub burst_period_us: u32,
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
    #[error("The sensor takes the other kind of value: pictures as bytes, or numbers")]
    OtherKindOfSensor,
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

enum UnitState {
    Sensor {
        areas: Vec<SensorArea>,
        has_new: bool,
        /// If any channel ever got a value
        was_set: bool,
    },
    Percentages {
        /// If its values are steps, which an agent can't read yet
        in_steps: bool,
        areas: Vec<MotorArea>,
        motors: Vec<PercentageMotor>,
        changed: Vec<bool>,
        scratch: Vec<Column>,
    },
    Grids {
        areas: Vec<MotorArea>,
        motors: Vec<GridMotor>,
        changed: Vec<bool>,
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
                    .map(|(coder, size)| {
                        let layout = match coder {
                            AreaCoder::Percentage(layout) => SensorLayout::Percentage(*layout),
                            AreaCoder::Grid(layout) => SensorLayout::Grid(*layout),
                            AreaCoder::Picture(layout) => SensorLayout::Picture(*layout),
                            _ => return Err(not_supported),
                        };
                        Ok(SensorArea {
                            layout,
                            size: *size,
                            channels: vec![Vec::new(); channels],
                            spare: Vec::new(),
                            number: None,
                        })
                    })
                    .collect::<Result<_, _>>()?;
                Ok(Self::Sensor {
                    areas,
                    has_new: false,
                    was_set: false,
                })
            }
            (Unit::Motor(_), UnitCoder::Areas(coders)) if matches!(coders.get(0), Some(AreaCoder::Grid(_))) => {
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
                    areas: motor_areas(),
                    motors,
                    changed: vec![false; channels],
                })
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
                    in_steps: request.frames() == Frames::Incremental,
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
            Self::Percentages { areas, .. } | Self::Grids { areas, .. } | Self::Servo { areas, .. } => {
                areas.get_mut(area).map(|area| &mut area.number)
            }
        };
        if let Some(slot) = slot {
            *slot = Some(number);
        }
    }
}

//endregion

pub struct FeagiAgent {
    zenoh_config: ZenohConfiguration,
    agent_id: Option<FeagiAgentIdentifier>,
    requests: heapless::Vec<CorticalUnitSpawnRequest, MAX_UNITS_OF_AGENT>,
    units: Vec<UnitState>,
    link: Link,
    last_sequence: u32,
    frame_buffer: Vec<u8>,
    motor_rate_hz: Option<f32>,
    /// Written for the registration
    description: Vec<u8>,
    /// The number of the Death area in the frames of this registration
    death_number: Option<u16>,
    /// Only servos pass it. Temporary, see [`crate::motor_gate`]
    gate: MotorGate<Vec<Slot>>,
    /// Where each unit's areas begin in the gate
    motor_slots: Vec<Vec<usize>>,
    started: Instant,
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
            gate: MotorGate::new(slots),
            motor_slots,
            started: Instant::now(),
            zenoh_config,
            agent_id: agent_id.into(),
            requests,
            units,
            link: Link::Down {
                next_attempt: Some(Instant::now()),
            },
            last_sequence: 0,
            frame_buffer: vec![0; max_bytes],
            motor_rate_hz: None,
            description: Vec::new(),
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
                        self.pass_gate();
                        Some(AgentEvent::Burst(BurstReport {
                            burst: header.burst,
                            newest_sensor_frame: header.newest_sensor_frame,
                            refused: header.refused,
                            is_dead,
                            burst_period_us: header.microseconds_between_bursts,
                        }))
                    }
                    BrainState::Replaced => Some(self.lose(LostReason::Replaced)),
                    BrainState::Stopping => Some(self.lose(LostReason::BrainStopping)),
                    BrainState::AreasChanged => Some(self.lose(LostReason::AreasChanged)),
                    BrainState::Paused | BrainState::Unknown => {
                        self.gate.end_moves();
                        (core::mem::replace(told, Told::Paused) != Told::Paused).then_some(AgentEvent::Paused)
                    }
                }
            }
            Ok(None) => {
                let silence = now.saturating_duration_since(*last_frame);
                if *told != Told::Silent && silence >= *silent_after {
                    *told = Told::Silent;
                    self.gate.clear();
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
        match Connection::open_described(
            self.zenoh_config.clone(),
            self.agent_id.as_ref(),
            &self.requests,
            &StimulatedAreas::new(),
            self.motor_rate_hz,
            &self.description,
        ) {
            Ok(connection) => {
                self.take_over(connection.registration().clone());
                self.gate.clear();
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
        self.units.iter_mut().for_each(UnitState::forget_values);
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
        self.gate.clear();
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

#[cfg(test)]
mod tests {
    use super::*;
    use feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
    use feagi_io_units::{MotorUnit, SensorUnit};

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
        let mut agent = FeagiAgent::new(network, id, &requests, SafeStop::LeftToController).unwrap();
        let Some(ValueShape::Numbers { values, .. }) = agent.sensor_shape(0, 0) else {
            panic!("a sensor has numbers")
        };
        assert!(agent.set_sensor(0, 0, 0, &vec![0.0; values.count() as usize]).is_ok());
        assert!(matches!(agent.motor_shape(1, 0), Some(ValueShape::Servo { channels: 1 })));
        assert_eq!(agent.motor_shape(1, agent.area_count(1).unwrap()), None);
        assert_eq!(agent.sensor_shape(1, 0), None);
    }

    /// The areas of a unit share one list of the channels that fired. With a second area, the silent one would pass
    /// for new, so a unit like that needs a list per area first
    #[test]
    fn no_motor_the_agent_takes_has_a_second_area_besides_the_servo() {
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
