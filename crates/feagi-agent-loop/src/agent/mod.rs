//! The agent side: sends sensor values, gets motor values, finds a brain and re-registers after a lost connection.
//! Nothing runs in the background: call [`FeagiAgent::next_event`] often.

mod motors;
mod sensors;
mod state;
pub use sensors::ValueShape;

use crate::connection::{ConnectionError, Node, Registered};
use crate::frames::{FrameError, SENSOR_HEADER_BYTES};
use crate::motor_gate::MotorGate;
use crate::registration::{check_units, FeagiAgentIdentifier, StimulatedAreas, UnitsError, MAX_UNITS_OF_AGENT};
use crate::safe_stop::SafeStop;
use core::future::{poll_fn, Future};
use core::ops::ControlFlow;
use core::pin::pin;
use core::task::Poll;
use core::time::Duration;
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::parallelism::feagi_channel::base_channels::base_channels::FeagiChannelReceiver;
use feagi_basis::parallelism::feagi_channel::base_channels::base_errors::FeagiChannelReceiveError;
use feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfiguration;
use feagi_io_units::{AreaCoder, CoderError, Column, CorticalUnitSpawnRequest, Frames, ServoLayout, ServoState, Unit, UnitCoder};
use motors::{GridMotor, MotorArea, PercentageMotor};
use sensors::{SensorArea, SensorLayout};
use state::AgentLoop;
use std::time::Instant;

/// How long [`FeagiAgent::next_event`] sleeps between looking for a brain frame
const POLL_INTERVAL: Duration = Duration::from_micros(500);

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
    #[error("This sensor takes another kind of value. Use `set_sensor_picture` for pictures and `set_sensor` for numbers")]
    OtherKindOfSensor,
    #[error("The value can't be sent: {0}")]
    Value(CoderError),
}

/// Why a value that had to arrive did not
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NotConfirmed {
    #[error("The brain stopped controlling this agent before it confirmed the value. The library doesn't stop the body: your program has to")]
    Lost(LostReason),
    #[error("The brain did not confirm the value in time. It may be paused")]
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
    state: AgentLoop,
    /// Made at the first attempt, and again after it ended
    node: Option<Node>,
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
            zenoh_config,
            agent_id: agent_id.into(),
            requests,
            state: AgentLoop::new(units, MotorGate::new(slots), motor_slots, max_bytes, Instant::now()),
            node: None,
        })
    }

    pub fn is_connected(&self) -> bool {
        self.state.is_connected()
    }

    /// Ends the wait after [`LostReason::Replaced`]. This agent then replaces the other one
    pub fn connect_again(&mut self) {
        self.state.connect_again(Instant::now());
    }

    /// Asks for this many brain frames per second instead of one after every burst, from the next registration on. The brain
    /// refuses more than its burst rate
    pub fn set_motor_rate(&mut self, motor_rate_hz: Option<f32>) {
        self.state.motor_rate_hz = motor_rate_hz;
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

    /// Waits for the next thing to happen, for about as long as `wait`. An attempt to connect can take some
    /// seconds longer
    pub fn next_event(&mut self, wait: Duration) -> AgentEvent {
        let end = Instant::now() + wait;
        loop {
            let now = Instant::now();
            if self.state.attempt_is_due(now) {
                return self.connect();
            }
            if let Some(event) = self.try_next_event(now) {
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
    /// The future may be dropped at any time: no brain frame is lost, and an attempt to connect starts anew.
    /// Connecting to the network still blocks, see [`Self::open_network`]
    pub async fn next_event_async<Sleep, Wait>(&mut self, wait: Duration, mut sleep: Sleep) -> AgentEvent
    where
        Sleep: FnMut(Duration) -> Wait,
        Wait: Future<Output = ()>,
    {
        let end = Instant::now() + wait;
        loop {
            let now = Instant::now();
            if self.state.attempt_is_due(now) {
                return self.connect_without_blocking().await;
            }
            if let Some(event) = self.try_next_event(now) {
                return event;
            }
            let now = Instant::now();
            if now >= end {
                return AgentEvent::Nothing;
            }
            let wake_at = self.state.wake_at().map_or(end, |at| at.min(end));
            let timer = sleep(wake_at.saturating_duration_since(now));
            // Without a registration, what arrives is of no use
            let Some(node) = self.node.as_ref().filter(|_| self.state.is_registered()) else {
                timer.await;
                continue;
            };
            let mut frame = pin!(FeagiChannelReceiver::async_recv_ref(node.brain_frames()));
            let mut timer = pin!(timer);
            let state = &mut self.state;
            // No await between taking a frame and giving its event, or a dropped future would lose it
            let event = poll_fn(|context| {
                if let Poll::Ready(received) = frame.as_mut().poll(context) {
                    // A closed channel is seen at the next look
                    let event = match &received {
                        Ok(item) => item
                            .0
                            .as_ref()
                            .and_then(|sample| state.on_frame(&sample.payload, Instant::now()).break_value()),
                        Err(_) => None,
                    };
                    return Poll::Ready(event.flatten());
                }
                timer.as_mut().poll(context).map(|()| None)
            })
            .await;
            if let Some(event) = event {
                return event;
            }
        }
    }

    /// What there is to say without waiting and without connecting
    fn try_next_event(&mut self, now: Instant) -> Option<AgentEvent> {
        if !self.state.is_registered() {
            return None;
        }
        let node = self.node.as_ref()?;
        loop {
            match FeagiChannelReceiver::try_recv_ref(node.brain_frames()) {
                Ok(item) => {
                    let Some(sample) = &item.0 else { continue };
                    if let ControlFlow::Break(event) = self.state.on_frame(&sample.payload, now) {
                        return event;
                    }
                }
                Err(FeagiChannelReceiveError::ChannelClosed) => break,
                Err(_) => return self.state.on_time(now),
            }
        }
        self.node = None;
        self.state.network_ended(now)
    }

    fn connect(&mut self) -> AgentEvent {
        if let Err(error) = self.open_network() {
            return self.not_connected(error);
        }
        let outcome = block_on_thread(self.register());
        self.finish_attempt(outcome)
    }

    async fn connect_without_blocking(&mut self) -> AgentEvent {
        if let Err(error) = self.open_node().await {
            return self.not_connected(error);
        }
        let outcome = self.register().await;
        self.finish_attempt(outcome)
    }

    async fn register(&mut self) -> Result<Registered, ConnectionError> {
        let node = self.node.as_mut().expect("the network was opened");
        // Old frames would take the room of the first new ones
        while FeagiChannelReceiver::try_recv_ref(node.brain_frames()).is_ok() {}
        node.register(self.agent_id.as_ref(), &self.requests, &StimulatedAreas::new(), self.state.motor_rate_hz)
            .await
    }

    fn finish_attempt(&mut self, outcome: Result<Registered, ConnectionError>) -> AgentEvent {
        match outcome {
            Ok(registered) => {
                self.state.registered(registered, Instant::now());
                AgentEvent::Connected
            }
            Err(error) => {
                // The network itself failed. A new node at the next attempt
                if matches!(error, ConnectionError::Worker(_) | ConnectionError::Channel(_)) {
                    self.node = None;
                }
                self.not_connected(error)
            }
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use core::task::{Context, Waker};
    use feagi_basis::parallelism::feagi_channel::base_channels::base_channels::FeagiChannelTransmitter;
    use feagi_basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
    use feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
    use feagi_interop::transport::zenoh::zenoh_worker_requests::{ZenohItem, ZenohSample};
    use feagi_io_units::{MotorUnit, SensorUnit};

    /// [`FeagiAgent::next_event_async`] drops its wait for a frame when the sleep ends first
    #[test]
    fn a_dropped_wait_for_a_frame_loses_none() {
        let (frames, received) = FeagiChannelAllocBuilder::<ZenohItem<ZenohSample>>::create_channels(2);
        let mut context = Context::from_waker(Waker::noop());
        for sent_before_the_drop in [false, true] {
            let send = || {
                let sample = ZenohSample {
                    key: String::new(),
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

    #[test]
    fn after_the_network_ended_the_next_attempt_connects_to_it_again() {
        // Listens and finds nobody, so no other program is needed
        let mut network = ZenohConfigurationBuilder::new();
        network.set_ws_server_bind("127.0.0.1:0".parse().unwrap());
        let id = FeagiAgentIdentifier::try_new("alone").unwrap();
        let requests = [CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PositionalServo))];
        let mut agent = FeagiAgent::new(network.build().unwrap(), id, &requests, SafeStop::LeftToController).unwrap();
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
