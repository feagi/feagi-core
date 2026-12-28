//! Motor values burst by burst, for outputs where each burst counts, such as the notes of an instrument.
//! Off until [`FeagiAgent::set_ordered_motors`]: without it an agent holds only the values of the newest burst

use super::motors::midi_channel;
use super::{BurstReport, FeagiAgent, FeagiAgentError, LostReason, UnitState};
use crate::feagi_agent_loop::agent_loop::SILENCE;
use crate::feagi_agent_loop::burst_count::BurstCount;
use core::num::NonZeroUsize;
use core::time::Duration;
use crate::feagi_io_units::{MidiControls, MidiLayout};
use std::collections::VecDeque;

/// What [`FeagiAgent::next_ordered_motors`] gives, in this order
#[derive(Debug, Clone)]
pub enum OrderedMotors {
    /// The brain was lost. Release what is held. No burst from before the loss follows
    Lost(LostReason),
    /// The brain was paused. Release what is held. No burst from before the pause follows
    Paused,
    /// The values of this many bursts are missing before the next one, as their frames did not arrive, the queue was full
    /// or they waited too long. Release what is held, as a release may be among them. A burst that a motor rate leaves
    /// out doesn't count
    Discontinuity {
        bursts: u32,
    },
    Burst(MotorSnapshot),
}

/// The motor values after one burst
#[derive(Debug, Clone)]
pub struct MotorSnapshot {
    pub report: BurstReport,
    /// One per unit of the agent
    units: Vec<UnitValues>,
    /// When its frame came, in the loop's time
    came: Duration,
}

#[derive(Debug, Clone)]
enum UnitValues {
    /// A sensor, which gives no values
    Nothing,
    Numbers {
        /// Empty if the values are steps, which an agent can't read yet
        areas: Vec<Vec<f32>>,
        changed: Vec<bool>,
    },
    Midi {
        layout: MidiLayout,
        notes: Vec<f32>,
        controls: Vec<Option<f32>>,
    },
}

impl MotorSnapshot {
    /// As [`FeagiAgent::motor_values`] after this burst
    pub fn motor_values(&self, unit: usize, area: usize) -> Option<&[f32]> {
        match self.units.get(unit)? {
            UnitValues::Numbers { areas, .. } => areas.get(area).map(Vec::as_slice),
            _ => None,
        }
    }

    /// As [`FeagiAgent::changed_channels`] after this burst
    pub fn changed_channels(&self, unit: usize) -> Option<&[bool]> {
        match self.units.get(unit)? {
            UnitValues::Numbers { changed, .. } => Some(changed),
            _ => None,
        }
    }

    /// As [`FeagiAgent::motor_midi`] after this burst
    pub fn motor_midi(&self, unit: usize, channel: u16) -> Option<(&[f32], &MidiControls)> {
        let UnitValues::Midi { layout, notes, controls } = self.units.get(unit)? else {
            return None;
        };
        midi_channel(layout, notes, controls, channel)
    }
}

impl UnitState {
    /// A copy of what a program can read of this unit. None for a kind that can't be given burst by burst
    fn values(&self) -> Option<UnitValues> {
        match self {
            Self::Sensor { .. } => Some(UnitValues::Nothing),
            Self::Percentages {
                motors, changed, in_steps, ..
            } => Some(UnitValues::Numbers {
                areas: motors.iter().filter(|_| !in_steps).map(|motor| motor.values.clone()).collect(),
                changed: changed.clone(),
            }),
            Self::Grids { motors, changed, .. } => Some(UnitValues::Numbers {
                areas: motors.iter().map(|motor| motor.values.clone()).collect(),
                changed: changed.clone(),
            }),
            Self::Midi { layout, notes, controls, .. } => Some(UnitValues::Midi {
                layout: *layout,
                notes: notes.clone(),
                controls: controls.clone(),
            }),
            Self::Pictures { .. }
            | Self::Spectra { .. }
            | Self::Sliders { .. }
            | Self::Switches { .. }
            | Self::Poses { .. }
            | Self::Servo { .. }
            | Self::Pointer { .. }
            | Self::Gaze { .. } => None,
        }
    }
}

/// The snapshots that wait to be taken, and what broke their order
pub(super) struct OrderedQueue {
    capacity: NonZeroUsize,
    snapshots: VecDeque<MotorSnapshot>,
    /// A loss or a pause that the program didn't take yet
    interruption: Option<OrderedMotors>,
    /// Bursts missing before the oldest snapshot
    missing: u32,
    /// Since the last interruption
    count: BurstCount,
}

impl OrderedQueue {
    fn new(capacity: NonZeroUsize) -> Self {
        Self {
            capacity,
            snapshots: VecDeque::new(),
            interruption: None,
            missing: 0,
            count: BurstCount::default(),
        }
    }

    /// If the values of a burst were given since the last interruption
    pub(super) fn has_started(&self) -> bool {
        self.count.has_started()
    }

    /// Notes that a frame of `burst` arrived, with or without values
    pub(super) fn hear(&mut self, burst: u32) {
        let left_out = self.count.hear(burst);
        if left_out > 0 {
            self.drop_waiting(left_out);
        }
    }

    /// The values of this burst waited too long to be acted on, so they and all before them count as missing
    pub(super) fn skip(&mut self, burst: u32) {
        self.hear(burst);
        self.drop_waiting(1);
    }

    /// Empties the queue, and counts what was in it as missing with the `left_out` bursts
    fn drop_waiting(&mut self, left_out: u32) {
        let dropped = u32::try_from(self.snapshots.len()).unwrap_or(u32::MAX);
        self.missing = self.missing.saturating_add(dropped).saturating_add(left_out);
        self.snapshots.clear();
    }

    /// Adds the values after a burst. A full queue, or a lost burst, empties it
    pub(super) fn push(&mut self, report: BurstReport, units: &[UnitState], came: Duration) {
        self.hear(report.burst);
        if self.snapshots.len() >= self.capacity.get() {
            self.drop_waiting(0);
        }
        // A unit that gives nothing was refused at the start
        let units = units.iter().map(|unit| unit.values().unwrap_or(UnitValues::Nothing)).collect();
        self.snapshots.push_back(MotorSnapshot { report, units, came });
    }

    /// A loss or a pause makes all that waits stale. A loss is not replaced by a pause
    pub(super) fn interrupt(&mut self, interruption: OrderedMotors) {
        self.clear();
        if !matches!((&self.interruption, &interruption), (Some(OrderedMotors::Lost(_)), OrderedMotors::Paused)) {
            self.interruption = Some(interruption);
        }
    }

    /// Drops the snapshots, as at the end of a connection. An interruption that waits stays
    pub(super) fn clear(&mut self) {
        self.snapshots.clear();
        self.missing = 0;
        self.count = BurstCount::default();
    }

    /// What waited unread too long by `now` is as old as a lost burst
    fn pop(&mut self, now: Duration) -> Option<OrderedMotors> {
        if let Some(interruption) = self.interruption.take() {
            return Some(interruption);
        }
        while self.snapshots.front().is_some_and(|oldest| now.saturating_sub(oldest.came) >= SILENCE) {
            self.snapshots.pop_front();
            self.missing = self.missing.saturating_add(1);
        }
        if self.missing > 0 {
            return Some(OrderedMotors::Discontinuity {
                bursts: core::mem::take(&mut self.missing),
            });
        }
        self.snapshots.pop_front().map(OrderedMotors::Burst)
    }
}

impl FeagiAgent {
    /// Keeps the motor values of every burst, at most `capacity` of them, for [`Self::next_ordered_motors`]. What waited
    /// before is dropped. Refused for an agent with a unit that can move something, or with image sliders, and nothing
    /// changes then. This works for sensors, motor values and MIDI that move nothing, not for pictures, sound or image
    /// sliders. A burst that [`Self::set_motor_rate`] leaves out gives no snapshot, and is no discontinuity
    pub fn set_ordered_motors(&mut self, capacity: NonZeroUsize) -> Result<(), FeagiAgentError> {
        let refused = |unit: &UnitState| unit.is_movable() || unit.values().is_none();
        if let Some(unit) = self.state.units.iter().position(refused) {
            return Err(FeagiAgentError::NotOrdered { unit: unit as u8 });
        }
        self.state.ordered = Some(OrderedQueue::new(capacity));
        Ok(())
    }

    /// The next of what happened, oldest first, after reading what arrived. Never waits. None if nothing waits, or
    /// without [`Self::set_ordered_motors`]. [`Self::next_event`] has to be called as before: it connects, and gives
    /// every death and refusal, also those of bursts that are dropped here or covered by a pause. A loss drops what was
    /// before it
    pub fn next_ordered_motors(&mut self) -> Option<OrderedMotors> {
        self.state.ordered.as_ref()?;
        self.read_waiting();
        let now = self.state.time(std::time::Instant::now());
        self.state.ordered.as_mut()?.pop(now)
    }
}

#[cfg(test)]
mod tests {
    use super::super::motors::tests::{agent_of, fire, instruments, midi_payload, played, register_instruments};
    use super::super::{AgentEvent, ValueShape};
    use super::*;
    use crate::feagi_agent_loop::agent_loop::SILENCE;
    use crate::feagi_agent_loop::frames::{BrainHeader, BrainState, FrameError, FrameWriter, SensorNote};
    use crate::feagi_agent_loop::registration::FeagiAgentIdentifier;
    use crate::feagi_agent_loop::safe_stop::SafeStop;
    use core::time::Duration;
    use crate::basis::parallelism::block_on_thread;
    use crate::basis::parallelism::feagi_channel::base_channels::base_channels::FeagiChannelTransmitter;
    use crate::basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
    use crate::feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
    use crate::feagi_interop::transport::zenoh::zenoh_worker_requests::{ZenohItem, ZenohReceiver, ZenohSample};
    use crate::feagi_io_units::{CorticalUnitSpawnRequest, MidiControl, MotorUnit, SensorUnit, Unit, Voxel};
    use std::time::Instant;

    const NO_CONTROLS: MidiControls = [None; MidiControl::COUNT];
    const ON: [f32; 4] = [0.0, 1.0, 0.0, 0.0];
    const OFF: [f32; 4] = [0.0; 4];

    /// What a frame that is only a header tells the program
    fn said(agent: &mut FeagiAgent, state: BrainState, burst: u32) -> Option<AgentEvent> {
        let payload = header_frame(state, burst, true, None);
        agent.state.on_frame(&payload, Instant::now(), Instant::now())
    }

    fn capacity(snapshots: usize) -> NonZeroUsize {
        NonZeroUsize::new(snapshots).expect("not zero")
    }

    /// The voxels of the note of [`ON`] on the first instrument
    fn note(layout: MidiLayout) -> Vec<(u16, Voxel)> {
        played(layout, 0, 0, &ON, &NO_CONTROLS)
    }

    /// A brain frame that is only a header
    fn header_frame(state: BrainState, burst: u32, has_motor_values: bool, refused: Option<(u32, FrameError)>) -> Vec<u8> {
        let header = BrainHeader {
            state,
            session: 1,
            burst,
            sensor_note: SensorNote::Nothing,
            refused,
            microseconds_between_bursts: 10_000,
            has_motor_values,
            time_ms: 0,
        };
        let mut buffer = [0; 64];
        FrameWriter::new_brain(&mut buffer, header).expect("room").finish().to_vec()
    }

    /// The frame of a burst whose values the brain left out
    fn short(agent: &mut FeagiAgent, burst: u32) {
        let payload = header_frame(BrainState::Running, burst, false, None);
        assert!(agent.state.on_frame(&payload, Instant::now(), Instant::now()).is_none());
    }

    /// As [`FeagiAgent::next_event`] keeps what a frame says
    fn keep(agent: &mut FeagiAgent, payload: &[u8]) {
        if let Some(event) = agent.state.on_frame(payload, Instant::now(), Instant::now()) {
            agent.keep(event);
        }
    }

    fn take(agent: &mut FeagiAgent) -> OrderedMotors {
        agent.next_ordered_motors().expect("something waits")
    }

    /// The burst number and the notes of the next snapshot
    fn take_notes(agent: &mut FeagiAgent) -> (u32, Vec<f32>) {
        match take(agent) {
            OrderedMotors::Burst(snapshot) => {
                let (notes, _) = snapshot.motor_midi(0, 0).expect("an instrument");
                (snapshot.report.burst, notes.to_vec())
            }
            other => panic!("{other:?}"),
        }
    }

    /// The instruments with ordered delivery
    fn ordered(snapshots: usize) -> (FeagiAgent, MidiLayout) {
        let (mut agent, [layout, _]) = instruments();
        agent.set_ordered_motors(capacity(snapshots)).expect("nothing moves");
        (agent, layout)
    }

    #[test]
    fn every_burst_is_given_in_order_with_its_report() {
        let (mut agent, layout) = ordered(8);
        fire(&mut agent, 100, &note(layout));
        fire(&mut agent, 101, &[]);
        fire(&mut agent, 102, &note(layout));
        // A double frame adds nothing
        let payload = midi_payload(&agent, 102, &[]);
        assert!(agent.state.on_frame(&payload, Instant::now(), Instant::now()).is_none());
        for (burst, notes) in [(100, ON), (101, OFF), (102, ON)] {
            assert_eq!(take_notes(&mut agent), (burst, notes.to_vec()));
        }
        assert!(agent.next_ordered_motors().is_none());
        // The newest values stay readable as before
        assert_eq!(agent.motor_midi(0, 0).map(|(notes, _)| notes), Some(ON.as_slice()));
    }

    #[test]
    fn a_refusal_comes_with_its_burst() {
        let (mut agent, _) = ordered(2);
        let mut buffer = [0; 64];
        let header = BrainHeader {
            state: BrainState::Running,
            session: 1,
            burst: 7,
            sensor_note: SensorNote::Nothing,
            refused: Some((3, FrameError::TooOld)),
            microseconds_between_bursts: 10_000,
            has_motor_values: true,
            time_ms: 0,
        };
        let payload = FrameWriter::new_brain(&mut buffer, header).expect("room").finish();
        agent.state.on_frame(payload, Instant::now(), Instant::now()).expect("a burst");
        let OrderedMotors::Burst(snapshot) = take(&mut agent) else {
            panic!("a burst")
        };
        assert_eq!(snapshot.report.refused, Some((3, FrameError::TooOld)));
        assert!(!snapshot.report.is_dead);
    }

    #[test]
    fn a_full_queue_and_left_out_bursts_are_counted_discontinuities() {
        let (mut agent, layout) = ordered(2);
        for burst in 100..103 {
            fire(&mut agent, burst, &note(layout));
        }
        assert!(matches!(take(&mut agent), OrderedMotors::Discontinuity { bursts: 2 }));
        assert_eq!(take_notes(&mut agent), (102, ON.to_vec()));
        fire(&mut agent, 103, &note(layout));
        // 104 and 105 don't arrive, so 103 is of no use either
        fire(&mut agent, 106, &[]);
        assert!(matches!(take(&mut agent), OrderedMotors::Discontinuity { bursts: 3 }));
        assert_eq!(take_notes(&mut agent), (106, OFF.to_vec()));
        assert!(agent.next_ordered_motors().is_none());
    }

    #[test]
    fn a_pause_and_a_loss_come_first_and_leave_nothing_stale() {
        let (mut agent, layout) = ordered(8);
        fire(&mut agent, 100, &note(layout));
        assert!(matches!(said(&mut agent, BrainState::Paused, 100), Some(AgentEvent::Paused)));
        assert!(matches!(take(&mut agent), OrderedMotors::Paused));
        assert!(agent.next_ordered_motors().is_none());

        fire(&mut agent, 101, &note(layout));
        let lost = agent.state.on_time(Instant::now() + Duration::from_secs(1)).expect("silent");
        agent.keep(lost);
        assert!(matches!(take(&mut agent), OrderedMotors::Lost(LostReason::Silence)));
        assert!(agent.next_ordered_motors().is_none());

        // The same registration goes on, and no burst counts as missing over the loss
        fire(&mut agent, 120, &[]);
        assert_eq!(take_notes(&mut agent), (120, OFF.to_vec()));

        // Replaced, then a new registration before the program looked
        fire(&mut agent, 121, &note(layout));
        let replaced = said(&mut agent, BrainState::Replaced, 121);
        assert!(matches!(replaced, Some(AgentEvent::Lost(LostReason::Replaced))));
        let requests = agent.requests.clone();
        register_instruments(&mut agent, &requests);
        fire(&mut agent, 5, &note(layout));
        assert!(matches!(take(&mut agent), OrderedMotors::Lost(LostReason::Replaced)));
        assert_eq!(take_notes(&mut agent), (5, ON.to_vec()));

        fire(&mut agent, 6, &note(layout));
        agent.state.disconnect(None);
        assert!(agent.next_ordered_motors().is_none());
    }

    /// A brain frame as the network gives it
    fn sample(key: &str, payload: Vec<u8>) -> ZenohItem<ZenohSample> {
        ZenohItem(Some(ZenohSample {
            key: key.into(),
            payload,
            came: Instant::now(),
        }))
    }

    /// The key that the agent takes brain frames from
    fn brain_key(agent: &FeagiAgent) -> String {
        agent.state.brain_keys.as_ref().expect("registered")[0].as_str().to_string()
    }

    /// An instrument and a sensor with ordered delivery, that takes the brain's frames from `received`
    fn wired(received: ZenohReceiver<ZenohSample>) -> FeagiAgent {
        let requests = [
            CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::MidiOutput)),
            CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Proximity)),
        ];
        let mut network = ZenohConfigurationBuilder::new();
        // Listens and finds nobody, so no other program is needed
        network.set_ws_server_bind("127.0.0.1:0".parse().unwrap());
        let network = network.build().unwrap();
        let mut agent = FeagiAgent::new(network, crate::feagi_agent_loop::registration::test_uuid("one"), None::<FeagiAgentIdentifier>, &requests, SafeStop::LeftToController).expect("an agent");
        agent.set_ordered_motors(capacity(4)).expect("nothing moves");
        agent.open_network().expect("the network");
        agent.node.as_mut().expect("a node").hear(received);
        register_instruments(&mut agent, &requests);
        agent
    }

    fn set_sensor(agent: &mut FeagiAgent) {
        let Some(ValueShape::Numbers { values, .. }) = agent.sensor_shape(1, 0) else {
            panic!("a sensor has numbers")
        };
        let values = vec![0.0; values.count() as usize];
        agent.set_sensor(1, 0, 0, &values).expect("a value");
    }

    /// Frames read while a sensor value is sent, by the async wait, and the end of the network
    #[test]
    fn frames_read_by_sending_and_by_the_async_wait_are_kept() {
        let (frames, received) = FeagiChannelAllocBuilder::<ZenohItem<ZenohSample>>::create_channels(4);
        let mut agent = wired(received);
        let key = brain_key(&agent);
        let send = |payload| FeagiChannelTransmitter::try_send(&frames, sample(&key, payload)).expect("room");

        send(midi_payload(&agent, 100, &[]));
        set_sensor(&mut agent);
        assert!(agent.send().is_some());
        assert_eq!(agent.state.ordered.as_ref().map(|queue| queue.snapshots.len()), Some(1));
        assert_eq!(take_notes(&mut agent).0, 100);

        // The frame arrives while the wait sleeps
        assert!(matches!(agent.pending.take(), Some(AgentEvent::Burst(_))));
        let mut late = Some(sample(&key, midi_payload(&agent, 101, &[])));
        let event = block_on_thread(agent.next_event_async(Duration::from_secs(1), |_| {
            let mut item = late.take();
            let frames = &frames;
            // A timer that never ends, and sends the frame once the wait for it began
            core::future::poll_fn(move |_| {
                if let Some(item) = item.take() {
                    FeagiChannelTransmitter::try_send(frames, item).expect("room");
                }
                core::task::Poll::<()>::Pending
            })
        }));
        assert!(matches!(event, AgentEvent::Burst(report) if report.burst == 101));
        assert_eq!(take_notes(&mut agent).0, 101);

        send(midi_payload(&agent, 102, &[]));
        drop(frames);
        assert!(matches!(take(&mut agent), OrderedMotors::Lost(LostReason::RegistrationEnded)));
        assert!(agent.next_ordered_motors().is_none());
    }

    #[test]
    fn frames_without_values_between_bursts_are_no_discontinuity() {
        let (mut agent, layout) = ordered(8);
        // Only then do frames without values count
        agent.set_motor_rate(Some(20.0));
        let requests = agent.requests.clone();
        register_instruments(&mut agent, &requests);
        fire(&mut agent, 100, &note(layout));
        short(&mut agent, 101);
        fire(&mut agent, 102, &[]);
        // Repeated while the brain waits, and late
        short(&mut agent, 102);
        short(&mut agent, 101);
        short(&mut agent, 103);
        fire(&mut agent, 104, &note(layout));
        for (burst, notes) in [(100, ON), (102, OFF), (104, ON)] {
            assert_eq!(take_notes(&mut agent), (burst, notes.to_vec()));
        }
        assert!(agent.next_ordered_motors().is_none());

        // The frame of 105 doesn't arrive
        short(&mut agent, 106);
        assert!(matches!(take(&mut agent), OrderedMotors::Discontinuity { bursts: 1 }));
        fire(&mut agent, 108, &[]);
        assert!(matches!(take(&mut agent), OrderedMotors::Discontinuity { bursts: 1 }));
        assert_eq!(take_notes(&mut agent), (108, OFF.to_vec()));
    }

    /// The brain keeps the burst of before the agent registered, and says it in frames without values
    #[test]
    fn frames_without_values_before_the_first_burst_start_no_count() {
        let (mut agent, layout) = ordered(8);
        short(&mut agent, 0);
        fire(&mut agent, 23, &note(layout));
        fire(&mut agent, 24, &[]);
        for burst in [23, 24] {
            assert_eq!(take_notes(&mut agent).0, burst);
        }
        assert!(agent.next_ordered_motors().is_none());
    }

    #[test]
    fn left_out_and_lost_bursts_are_told_apart_over_the_wrap() {
        let (mut agent, layout) = ordered(8);
        // Only then do frames without values count
        agent.set_motor_rate(Some(20.0));
        let requests = agent.requests.clone();
        register_instruments(&mut agent, &requests);
        fire(&mut agent, u32::MAX - 1, &note(layout));
        short(&mut agent, u32::MAX);
        fire(&mut agent, 0, &[]);
        short(&mut agent, 1);
        fire(&mut agent, 2, &note(layout));
        for burst in [u32::MAX - 1, 0, 2] {
            assert_eq!(take_notes(&mut agent).0, burst);
        }
        keep(&mut agent, &header_frame(BrainState::Running, u32::MAX, true, None));
        assert!(agent.next_ordered_motors().is_none(), "late");
        fire(&mut agent, 4, &[]);
        assert!(matches!(take(&mut agent), OrderedMotors::Discontinuity { bursts: 1 }));
        assert_eq!(take_notes(&mut agent).0, 4);
    }

    #[test]
    fn without_a_motor_rate_a_frame_without_values_hides_no_lost_burst() {
        let (mut agent, layout) = ordered(8);
        fire(&mut agent, 100, &note(layout));
        // As a heartbeat that carries the number of a burst whose frame was lost
        short(&mut agent, 101);
        fire(&mut agent, 102, &[]);
        assert!(matches!(take(&mut agent), OrderedMotors::Discontinuity { bursts: 2 }));
        assert_eq!(take_notes(&mut agent).0, 102);
    }

    #[test]
    fn values_that_waited_too_long_are_counted_as_missing() {
        let (mut agent, layout) = ordered(8);
        // Read 0.45 s after it came
        fire(&mut agent, 100, &note(layout));
        let payload = midi_payload(&agent, 101, &note(layout));
        let came = Instant::now();
        agent.state.on_frame(&payload, came, came + SILENCE).expect("a burst");
        assert!(matches!(take(&mut agent), OrderedMotors::Discontinuity { bursts: 2 }));
        assert!(agent.next_ordered_motors().is_none());
        // Taken 0.45 s after it came
        fire(&mut agent, 102, &note(layout));
        let later = agent.state.time(Instant::now()) + SILENCE;
        let queue = agent.state.ordered.as_mut().expect("asked for");
        assert!(matches!(queue.pop(later), Some(OrderedMotors::Discontinuity { bursts: 1 })));
        assert!(queue.pop(later).is_none());
    }

    #[test]
    fn a_motor_rate_set_while_registered_changes_nothing_yet() {
        let (mut agent, layout) = ordered(8);
        fire(&mut agent, 100, &note(layout));
        agent.set_motor_rate(Some(20.0));
        short(&mut agent, 101);
        fire(&mut agent, 102, &[]);
        assert!(matches!(take(&mut agent), OrderedMotors::Discontinuity { bursts: 2 }));
    }

    #[test]
    fn a_note_is_released_when_the_values_after_it_are_dropped() {
        let (mut agent, layout) = ordered(8);
        fire(&mut agent, 100, &note(layout));
        let payload = midi_payload(&agent, 101, &note(layout));
        let came = Instant::now();
        // Read too late to be acted on
        agent.state.on_frame(&payload, came, came + SILENCE).expect("a burst");
        assert_eq!(agent.motor_midi(0, 0).map(|(notes, _)| notes), Some(OFF.as_slice()));

        fire(&mut agent, 102, &note(layout));
        // Came after a gap, so it is held back or starts anew
        let payload = midi_payload(&agent, 103, &[]);
        let later = Instant::now() + SILENCE + SILENCE;
        agent.state.on_frame(&payload, later, later);
        assert_eq!(agent.motor_midi(0, 0).map(|(notes, _)| notes), Some(OFF.as_slice()));
    }

    #[test]
    fn with_a_motor_rate_values_held_back_after_a_gap_count_as_missing() {
        let (mut agent, layout) = ordered(8);
        agent.set_motor_rate(Some(20.0));
        let requests = agent.requests.clone();
        register_instruments(&mut agent, &requests);
        fire(&mut agent, 100, &note(layout));
        assert_eq!(take_notes(&mut agent).0, 100);
        let payload = midi_payload(&agent, 101, &note(layout));
        let later = Instant::now() + SILENCE + SILENCE;
        assert!(agent.state.on_frame(&payload, later, later).is_none(), "held back");
        agent.state.ordered.as_mut().expect("asked for").hear(102);
        assert!(matches!(
            agent.state.ordered.as_mut().expect("asked for").pop(Duration::ZERO),
            Some(OrderedMotors::Discontinuity { bursts: 1 })
        ));
    }

    #[test]
    fn a_pause_starts_the_count_anew() {
        let (mut agent, layout) = ordered(8);
        fire(&mut agent, 100, &note(layout));
        assert!(matches!(said(&mut agent, BrainState::Paused, 100), Some(AgentEvent::Paused)));
        assert!(said(&mut agent, BrainState::Paused, 100).is_none());
        assert!(matches!(take(&mut agent), OrderedMotors::Paused));
        short(&mut agent, 130);
        fire(&mut agent, 131, &[]);
        assert_eq!(take_notes(&mut agent).0, 131);
        assert!(agent.next_ordered_motors().is_none());
    }

    #[test]
    fn overflow_keeps_death_and_refusal_and_a_refusal_loses_no_values() {
        let (mut agent, layout) = ordered(8);
        let refused = Some((3, FrameError::WrongVersion));
        fire(&mut agent, 100, &note(layout));
        keep(&mut agent, &header_frame(BrainState::Running, 101, true, refused));
        for burst in [100, 101] {
            assert_eq!(take_notes(&mut agent).0, burst);
        }
        assert!(agent.next_ordered_motors().is_none());

        let (mut agent, _) = ordered(1);
        let dead = BurstReport {
            burst: 99,
            newest_sensor_frame: None,
            refused: None,
            is_dead: true,
            burst_period_us: 10_000,
        };
        agent.keep(AgentEvent::Burst(dead));
        for (burst, refused) in [(100, refused), (101, None), (102, None)] {
            keep(&mut agent, &header_frame(BrainState::Running, burst, true, refused));
        }
        assert!(matches!(take(&mut agent), OrderedMotors::Discontinuity { bursts: 2 }));
        assert!(matches!(agent.pending.take(), Some(AgentEvent::Burst(report)) if report.is_dead && report.refused == refused));
    }

    /// Frames without values read while a sensor value is sent, and a refusal that a pause covers
    #[test]
    fn sending_keeps_the_count_and_the_refusal() {
        let (frames, received) = FeagiChannelAllocBuilder::<ZenohItem<ZenohSample>>::create_channels(4);
        let mut agent = wired(received);
        // Only then do frames without values count
        agent.set_motor_rate(Some(20.0));
        let requests = agent.requests.clone();
        register_instruments(&mut agent, &requests);
        let key = brain_key(&agent);
        let send = |payload| FeagiChannelTransmitter::try_send(&frames, sample(&key, payload)).expect("room");
        let refused = Some((3, FrameError::WrongVersion));
        send(midi_payload(&agent, 100, &[]));
        send(header_frame(BrainState::Running, 101, false, refused));
        send(midi_payload(&agent, 102, &[]));
        set_sensor(&mut agent);
        assert!(agent.send().is_some());
        for burst in [100, 102] {
            assert_eq!(take_notes(&mut agent).0, burst);
        }
        assert!(agent.next_ordered_motors().is_none());
        assert!(matches!(agent.pending.take(), Some(AgentEvent::Burst(report)) if report.refused == refused));

        send(header_frame(BrainState::Running, 103, true, refused));
        send(header_frame(BrainState::Paused, 103, true, None));
        assert!(matches!(take(&mut agent), OrderedMotors::Paused));
        assert!(matches!(agent.pending.take(), Some(AgentEvent::Paused)));
        send(midi_payload(&agent, 110, &[]));
        assert_eq!(take_notes(&mut agent).0, 110);
        assert!(matches!(agent.pending.take(), Some(AgentEvent::Burst(report)) if report.refused == refused));
    }

    #[test]
    fn without_asking_only_the_newest_values_are_held() {
        let (mut agent, [layout, _]) = instruments();
        fire(&mut agent, 100, &note(layout));
        fire(&mut agent, 101, &[]);
        assert!(agent.next_ordered_motors().is_none());
        assert_eq!(agent.motor_midi(0, 0).map(|(notes, _)| notes), Some(OFF.as_slice()));
    }

    #[test]
    fn a_unit_that_moves_or_takes_commands_once_is_refused() {
        for motor in [
            MotorUnit::PositionalServo,
            MotorUnit::RotaryMotor,
            MotorUnit::ImageEnhancements,
            MotorUnit::SimpleVisionOutput,
            MotorUnit::AudioOutput,
        ] {
            let mut agent = agent_of(CorticalUnitSpawnRequest::new(Unit::Motor(motor))).expect("an agent");
            let refused = agent.set_ordered_motors(capacity(1));
            assert_eq!(refused, Err(FeagiAgentError::NotOrdered { unit: 0 }), "{motor:?}");
            assert!(agent.state.ordered.is_none());
            assert!(!agent.allow_motion(), "no brain");
        }
    }
}
