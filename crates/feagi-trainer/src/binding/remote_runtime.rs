//! [`FeagiRuntime`] over the network, best effort and not benchmark grade: `step` counts bursts that used the sensor frame.
//! A frame no burst used is resent with the same number, so rewards apply once; lost ones count in `rewards_unconfirmed`.

use std::fmt::Display;
use std::net::SocketAddr;
use std::num::NonZeroU32;
use std::thread::sleep;
use std::time::{Duration, Instant};

use feagi_core::genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use feagi_core::interop::node::agent_uuid::AgentUuidBytes;
use feagi_core::interop::transport::zenoh::zenoh_configuration::{ZenohConfiguration, ZenohConfigurationBuilder};
use feagi_core::io_units::CorticalUnitSpawnRequest;
use feagi_core::pns::connection::{Connection, ConnectionError};
use feagi_core::pns::frames::{areas_bytes, place_of, FrameWriter, SensorHeader, SENSOR_HEADER_BYTES};
use feagi_core::pns::registration::{
    check_units, AcceptedRegistration, CorticalIdBytes, FeagiAgentIdentifier, RegisteredArea, RegistrationRefusal, StimulatedAreas,
    MAX_STIMULATED_AREAS_OF_AGENT, MAX_UNITS_OF_AGENT,
};

use crate::binding::motor_watch::MotorWatch;
use crate::binding::reward::{AffectChannel, RewardSignal};
use crate::binding::reward_targets::RewardTargets;
use crate::binding::run_units::unit_name;
use crate::binding::runtime::FeagiRuntime;
use crate::binding::voxel_frame::{AreaPlace, VoxelFrame};
use crate::error::TrainerError;

/// How often a burst period is split when waiting for the next burst, so that a sensor frame is
/// sent early in the burst it follows.
const LOOKS_PER_BURST: u32 = 8;

/// A sensor frame that this many bursts didn't use is taken for lost, and is sent again.
const BURSTS_UNTIL_SENT_AGAIN: u64 = 5;

/// A running brain that used no sensor frame through this many of its bursts won't: the run can't go on. Counted in
/// bursts, so that a slow brain gets as many chances as a fast one
const BURSTS_WITHOUT_USE: u64 = 60;

/// The wait doesn't end sooner than this, so that a fast brain on a busy computer has time to catch up
const SHORTEST_WAIT_FOR_USE: Duration = Duration::from_secs(10);

/// How often a sample is presented again because a burst had no input.
const MOST_INTERRUPTIONS: u32 = 10;

/// A running brain that sends nothing for this many burst periods is gone.
const SILENT_BURSTS: u32 = 5;

/// Shortest silence that counts as gone, for brains with short bursts.
const SHORTEST_SILENCE: Duration = Duration::from_millis(250);

/// How long the first frame after registering may take.
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(5);

/// Pause between two tries to register.
const REGISTRATION_RETRY_PAUSE: Duration = Duration::from_millis(100);

/// A little over the time the brain keeps a program it lost. Refused for longer, another program has the UUID
const ELSEWHERE_TIMEOUT: Duration = Duration::from_secs(12);

/// Connection and timing parameters for [`RemoteFeagiRuntime`].
#[derive(Debug, Clone)]
pub struct RemoteRuntimeConfig {
    /// Where FEAGI's WebSocket server listens.
    pub server: SocketAddr,
    /// The brain keeps this agent's areas by it. Made once and kept, one running program per UUID.
    pub agent_uuid: AgentUuidBytes,
    /// Name this agent registers with, a label for people.
    pub agent_name: String,
    /// Every sensor and motor unit the run uses. See [`run_units`](crate::binding::run_units).
    pub units: Vec<CorticalUnitSpawnRequest>,
    /// The channels the run gives rewards on, none if it gives none. FEAGI refuses the run if one
    /// of their areas is missing.
    pub reward_channels: Vec<AffectChannel>,
    /// Which areas each of these channels stimulates.
    pub reward_targets: RewardTargets,
    /// How long one burst takes, `1 / burst_frequency`. Bursts are counted, so this only sizes
    /// the pauses between looks, the wait for a brain that went silent, and steps while paused.
    pub burst_period: Duration,
    /// How long to keep trying when no brain is found, or it isn't ready yet. The first try
    /// always runs to its end.
    pub registration_timeout: Duration,
    /// Pause between two looks for a motor frame in [`FeagiRuntime::collect_motor`].
    pub motor_poll_interval: Duration,
    /// How long [`FeagiRuntime::collect_motor`] waits for an output before it answers `None`.
    pub motor_collect_timeout: Duration,
}

/// Runtime bound to a live FEAGI, made by [`RemoteFeagiRuntime::connect_and_register`]; frames are [`VoxelFrame`]s.
pub struct RemoteFeagiRuntime {
    /// `None` after [`RemoteFeagiRuntime::shutdown`].
    connection: Option<Connection>,
    areas: LiveAreas,
    session: NonZeroU32,
    watch: MotorWatch,
    last_sequence: u32,
    rewards: LiveRewards,
    /// Frame of the sample, presented on every burst of the next `step`, then silenced.
    held_sensory: Option<HeldFrame>,
    /// The areas of the last sample, without voxels. Sent when a silence step follows, because
    /// an area that holds its last frame would repeat it for one more burst.
    silence: Option<VoxelFrame>,
    samples_interrupted: u32,
    /// When the last brain frame came, or `None` before the first.
    last_heard: Option<Instant>,
    registered_at: Instant,
    burst_period: Duration,
    motor_poll_interval: Duration,
    motor_collect_timeout: Duration,
}

/// A submitted sensor frame and the number it was first sent with.
struct HeldFrame {
    frame: VoxelFrame,
    sequence: u32,
}

/// The voxel of an area that gets a reward.
const REWARDED_VOXEL: [u32; 3] = [0, 0, 0];

/// The areas that get rewards, what waits for the next frame, and what went with the last one.
struct LiveRewards {
    channels: Vec<AffectChannel>,
    targets: RewardTargets,
    /// Every area of `targets` once, in the order they were registered.
    areas: StimulatedAreas,
    /// Charge for the area at the same place in `areas`, 0 if there is none.
    waiting: Vec<f32>,
    /// The charges the newest frame was sent with, to send it again.
    carried: Vec<f32>,
    /// The newest frame, if it carried a reward and no burst is known to have used it.
    in_flight: Option<u32>,
    given_up: u32,
}

impl LiveRewards {
    fn new(channels: Vec<AffectChannel>, targets: RewardTargets) -> Result<Self, TrainerError> {
        let mut areas = StimulatedAreas::new();
        for channel in &channels {
            for id in targets.cortical_ids_for(*channel)? {
                let id: CorticalIdBytes = id.to_bytes();
                if !areas.contains(&id) {
                    areas
                        .push(id)
                        .map_err(|_| TrainerError::Config(format!("the rewards of a run can go to at most {MAX_STIMULATED_AREAS_OF_AGENT} areas")))?;
                }
            }
        }
        Ok(Self {
            channels,
            targets,
            waiting: vec![0.0; areas.len()],
            carried: vec![0.0; areas.len()],
            areas,
            in_flight: None,
            given_up: 0,
        })
    }

    /// Adds to what waits already.
    fn add(&mut self, signal: &RewardSignal) -> Result<(), TrainerError> {
        if !self.channels.contains(&signal.channel) {
            return Err(TrainerError::Config(format!(
                "the run gives a reward on {:?}, but registered without that channel",
                signal.channel
            )));
        }
        for id in self.targets.cortical_ids_for(signal.channel)? {
            let place = self.areas.iter().position(|area| *area == id.to_bytes());
            if let Some(charge) = place.and_then(|place| self.waiting.get_mut(place)) {
                *charge += signal.magnitude as f32;
            }
        }
        Ok(())
    }

    fn is_waiting(&self) -> bool {
        self.waiting.iter().any(|charge| *charge != 0.0)
    }

    /// The new frame `sequence` takes the reward that waits. FEAGI refuses the frame before it from
    /// now on, so a reward in there that isn't confirmed is given up.
    fn put_into(&mut self, sequence: u32) {
        self.given_up += u32::from(self.in_flight.is_some());
        self.in_flight = self.is_waiting().then_some(sequence);
        std::mem::swap(&mut self.waiting, &mut self.carried);
        self.waiting.fill(0.0);
    }

    fn is_in_flight(&self) -> bool {
        self.in_flight.is_some()
    }

    /// A burst used the reward of the newest frame, if `watch` says so.
    fn confirm(&mut self, watch: &MotorWatch) {
        self.in_flight = self.in_flight.filter(|sequence| !watch.has_used(*sequence));
    }

    fn unconfirmed(&self) -> u32 {
        self.given_up + u32::from(self.is_in_flight())
    }
}

/// An error when a frame has waited too long to be used: through [`BURSTS_WITHOUT_USE`] bursts and at least
/// [`SHORTEST_WAIT_FOR_USE`]
fn check_waited(bursts: u64, waited: Duration) -> Result<(), TrainerError> {
    if bursts < BURSTS_WITHOUT_USE || waited < SHORTEST_WAIT_FOR_USE {
        return Ok(());
    }
    Err(TrainerError::Transient(format!(
        "FEAGI is running, but its neural engine has not used any data frame from the Trainer for {}. \
         Close other busy programs on the FEAGI computer and check the connection to it, then start the run again.",
        in_words(waited)
    )))
}

/// Whole seconds, minutes or hours, whichever reads best
fn in_words(time: Duration) -> String {
    let seconds = time.as_secs();
    match seconds {
        0..120 => format!("{seconds} seconds"),
        120..7_200 => format!("{} minutes", seconds / 60),
        _ => format!("{} hours", seconds / 3_600),
    }
}

/// Maps any foreign error onto a [`TrainerError::Runtime`].
fn rt<E: Display>(error: E) -> TrainerError {
    TrainerError::Runtime(error.to_string())
}

/// Counts the bursts a sample is presented for. After a burst without input it starts again.
#[derive(Debug)]
struct Presentation {
    bursts_wanted: u32,
    bursts_presented: u32,
    interruptions: u32,
}

impl Presentation {
    fn new(bursts_wanted: u32) -> Self {
        Self {
            bursts_wanted,
            bursts_presented: 0,
            interruptions: 0,
        }
    }

    fn is_done(&self) -> bool {
        self.bursts_presented >= self.bursts_wanted
    }

    /// `submit_sensory` has sent the frame for the first burst.
    fn has_to_send(&self) -> bool {
        self.bursts_presented > 0
    }

    /// A burst used the frame. If bursts before it had no input, it is the first one again.
    fn note_burst(&mut self, was_interrupted: bool) {
        self.bursts_presented += 1;
        if was_interrupted {
            self.interruptions += 1;
            if !self.is_given_up() {
                self.bursts_presented = 1;
            }
        }
    }

    fn is_given_up(&self) -> bool {
        self.interruptions > MOST_INTERRUPTIONS
    }
}

/// The registered areas, and the buffer a sensor frame is written into.
struct LiveAreas {
    units: Vec<CorticalUnitSpawnRequest>,
    registration: AcceptedRegistration,
    buffer: Vec<u8>,
}

impl LiveAreas {
    /// The registered area and its number in frames.
    fn find(&self, place: &AreaPlace) -> Option<(u16, &RegisteredArea)> {
        let unit = self
            .units
            .iter()
            .position(|unit| unit.unit() == place.unit && unit.group() == place.group)?;
        let number = self
            .registration
            .areas
            .iter()
            .position(|area| usize::from(area.unit) == unit && area.area == place.area)?;
        Some((u16::try_from(number).ok()?, self.registration.areas.get(number)?))
    }

    /// The place of the area with this number in frames, and its size.
    fn place(&self, number: u16) -> Option<(AreaPlace, [u32; 3])> {
        let area = self.registration.areas.get(usize::from(number))?;
        let unit = self.units.get(usize::from(area.unit))?;
        let place = AreaPlace {
            unit: unit.unit(),
            group: unit.group(),
            area: area.area,
        };
        Some((place, area.size))
    }

    /// Writes a sensor frame with the charge for each rewarded area. An error when an area isn't
    /// registered or a voxel is outside of it.
    fn write(&mut self, header: SensorHeader, frame: &VoxelFrame, rewards: &[f32]) -> Result<&[u8], TrainerError> {
        let mut buffer = std::mem::take(&mut self.buffer);
        let written = self.write_into(&mut buffer, header, frame, rewards);
        self.buffer = buffer;
        let length = written?;
        Ok(&self.buffer[..length])
    }

    fn write_into(&self, buffer: &mut [u8], header: SensorHeader, frame: &VoxelFrame, rewards: &[f32]) -> Result<usize, TrainerError> {
        let mut writer = FrameWriter::new_sensor(buffer, header).map_err(rt)?;
        for (place, voxels) in frame.areas() {
            let (number, area) = self
                .find(place)
                .ok_or_else(|| TrainerError::Config(format!("{} is not among the units this run registered", describe(place))))?;
            writer.start_area(number).map_err(rt)?;
            for voxel in voxels {
                let [x, y, z] = voxel.xyz();
                let voxel_place = place_of([x, y, z], area.size).ok_or_else(|| {
                    let [width, height, depth] = area.size;
                    TrainerError::Config(format!("voxel ({x},{y},{z}) of {} is outside {width}x{height}x{depth}", describe(place)))
                })?;
                writer.write_voxel(voxel_place, voxel.strength_value()).map_err(rt)?;
            }
        }
        for (place, charge) in rewards.iter().enumerate().filter(|(_, charge)| **charge != 0.0) {
            let size = self.registration.stimulated_areas.get(place);
            let voxel = size.and_then(|size| place_of(REWARDED_VOXEL, *size));
            let number = self.registration.number_of_stimulated_area(place);
            let (Some(voxel), Some(number)) = (voxel, number) else {
                return Err(TrainerError::Runtime(format!("FEAGI accepted the run without rewarded area {place}")));
            };
            writer.start_area(number).map_err(rt)?;
            writer.write_voxel(voxel, *charge).map_err(rt)?;
        }
        Ok(writer.finish().len())
    }
}

fn describe(place: &AreaPlace) -> String {
    let AreaPlace { unit, group, area } = place;
    format!("{} group {group} area {area}", unit_name(*unit))
}

/// The units with the numbers FEAGI's refusals use, e.g. `unit 0 (CountInput group 0)`.
fn unit_list(units: &[CorticalUnitSpawnRequest]) -> String {
    units
        .iter()
        .enumerate()
        .map(|(number, unit)| format!("unit {number} ({} group {})", unit_name(unit.unit()), unit.group()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// For the person who started the run: who has the input, and what to do. `unit` is its place in the request.
fn input_in_use(units: &[CorticalUnitSpawnRequest], unit: u8, used_by: Option<&str>) -> String {
    let input = units
        .get(usize::from(unit))
        .map_or_else(String::new, |unit| format!(" ({}, unit {})", unit.unit().definition().name, unit.group()));
    let program = used_by.map_or_else(|| "A program without a name".to_owned(), |name| format!("The program \"{name}\""));
    format!(
        "{program} already feeds this run's input{input}, so the run did not start. \
         Stop that program, or give the run its own input area."
    )
}

/// The rewarded areas with the numbers FEAGI's refusals use. Empty if there are none.
fn rewarded_area_list(areas: &[CorticalIdBytes]) -> String {
    let names = areas.iter().enumerate().map(|(place, id)| {
        let name = CorticalIdentifier::try_from_bytes(*id).map_or_else(|_| "?".to_string(), |id| id.to_string());
        format!("stimulated area {place} ({name}, for rewards)")
    });
    names.fold(String::new(), |list, name| list + ", " + &name)
}

/// The most bytes the rewards take in a frame, one voxel for each area.
fn reward_bytes(rewards: &LiveRewards) -> usize {
    areas_bytes(rewards.areas.iter().map(|_| 1)) as usize
}

/// Whether trying again can help: the brain may still be starting.
fn is_worth_another_try(error: &ConnectionError) -> bool {
    matches!(
        error,
        ConnectionError::NoBrainFound | ConnectionError::NoReply | ConnectionError::Refused(RegistrationRefusal::BrainNotReady)
    )
}

const AREAS_OF_ANOTHER: &str = "Another agent already uses the areas that this run needs. Stop that agent's program or forget the agent, then start the run again";

fn network(server: SocketAddr) -> Result<ZenohConfiguration, TrainerError> {
    let mut configuration = ZenohConfigurationBuilder::new();
    configuration.set_ws_client_target(server);
    configuration.build().map_err(rt)
}

impl RemoteFeagiRuntime {
    /// Connects, registers the run's units and waits for acceptance; their areas must be in the genome at the asked size.
    pub fn connect_and_register(config: RemoteRuntimeConfig) -> Result<Self, TrainerError> {
        let agent = FeagiAgentIdentifier::try_new(&config.agent_name)
            .map_err(|error| TrainerError::Config(format!("agent name '{}': {error}", config.agent_name)))?;
        let area_bytes = check_units(&config.units).map_err(|error| TrainerError::Config(error.to_string()))?;
        let area_bytes = usize::try_from(area_bytes).map_err(rt)?;
        // `check_units` made sure that they fit
        let units: heapless::Vec<CorticalUnitSpawnRequest, MAX_UNITS_OF_AGENT> = config.units.iter().copied().collect();
        let rewards = LiveRewards::new(config.reward_channels, config.reward_targets)?;

        let deadline = Instant::now() + config.registration_timeout;
        // An earlier run that ended without saying so holds its UUID until the brain gives it up
        let elsewhere_deadline = Instant::now() + ELSEWHERE_TIMEOUT;
        let connection = loop {
            match Connection::open(network(config.server)?, config.agent_uuid, &agent, &units, &rewards.areas) {
                Ok(connection) => break connection,
                Err(ConnectionError::Refused(RegistrationRefusal::AgentElsewhere)) if Instant::now() < elsewhere_deadline => {
                    sleep(REGISTRATION_RETRY_PAUSE);
                }
                Err(error) if is_worth_another_try(&error) && Instant::now() < deadline => {
                    sleep(REGISTRATION_RETRY_PAUSE);
                }
                Err(ConnectionError::Refused(RegistrationRefusal::SensorInUse { unit, used_by, .. })) => {
                    return Err(TrainerError::Runtime(input_in_use(&config.units, unit, used_by.as_ref().map(|name| name.as_str()))));
                }
                Err(error) => {
                    return Err(TrainerError::Runtime(format!(
                        "could not register {}{} with FEAGI at {}: {error}",
                        unit_list(&config.units),
                        rewarded_area_list(&rewards.areas),
                        config.server
                    )));
                }
            }
        };
        let registration = connection.registration().clone();
        // Areas without the wiring the run is for would score at chance
        let is_apart = (0u8..)
            .zip(config.units.iter().zip(&registration.groups))
            .any(|(place, (unit, group))| *group != unit.group() || registration.units_apart.contains(place));
        if is_apart {
            return Err(TrainerError::Runtime(AREAS_OF_ANOTHER.to_owned()));
        }
        Ok(Self {
            session: registration.session,
            areas: LiveAreas {
                units: config.units,
                registration,
                buffer: vec![0; SENSOR_HEADER_BYTES + area_bytes + reward_bytes(&rewards)],
            },
            rewards,
            connection: Some(connection),
            watch: MotorWatch::default(),
            last_sequence: 0,
            held_sensory: None,
            silence: None,
            samples_interrupted: 0,
            last_heard: None,
            registered_at: Instant::now(),
            burst_period: config.burst_period,
            motor_poll_interval: config.motor_poll_interval,
            motor_collect_timeout: config.motor_collect_timeout,
        })
    }

    /// How many rewards were sent, but no burst is known to have used them. FEAGI was paused then,
    /// or the step ended with an error. They may have been given or not, and are not given again.
    pub fn rewards_unconfirmed(&self) -> u32 {
        self.rewards.unconfirmed()
    }

    /// How many samples had bursts without input until the end, as their frames kept coming too late.
    /// The computer or the connection is too slow for the brain's refresh rate then.
    pub fn samples_interrupted(&self) -> u32 {
        self.samples_interrupted
    }

    /// The session number FEAGI gave at registration.
    pub fn session(&self) -> NonZeroU32 {
        self.session
    }

    /// Leaves FEAGI and closes the connection. Does nothing the second time.
    pub fn shutdown(&mut self) -> Result<(), TrainerError> {
        if let Some(connection) = self.connection.take() {
            connection.close();
        }
        Ok(())
    }

    fn connection(&self) -> Result<&Connection, TrainerError> {
        self.connection
            .as_ref()
            .ok_or_else(|| TrainerError::Runtime("the connection to FEAGI is closed".to_string()))
    }

    /// Sends a new sensor frame, with the reward that waits, and returns its number.
    fn publish(&mut self, frame: &VoxelFrame) -> Result<u32, TrainerError> {
        let sequence = self.last_sequence.wrapping_add(1).max(1);
        self.rewards.put_into(sequence);
        self.send(frame, sequence)?;
        self.last_sequence = sequence;
        Ok(sequence)
    }

    /// Sends the newest frame once more, with its number and its reward.
    fn send_again(&mut self, frame: &VoxelFrame, sequence: u32) -> Result<(), TrainerError> {
        self.watch.expect_copy(sequence);
        self.send(frame, sequence)
    }

    fn send(&mut self, frame: &VoxelFrame, sequence: u32) -> Result<(), TrainerError> {
        let connection = self
            .connection
            .as_ref()
            .ok_or_else(|| TrainerError::Runtime("the connection to FEAGI is closed".to_string()))?;
        let header = SensorHeader {
            session: self.session.get(),
            sequence,
            echo_ms: connection.brain_time_ms(),
        };
        connection.send_sensor_frame(self.areas.write(header, frame, &self.rewards.carried)?);
        Ok(())
    }

    /// Takes in every brain frame that has arrived.
    fn read_arrived(&mut self) -> Result<(), TrainerError> {
        loop {
            let areas = &self.areas;
            let next = self.connection()?.read_next(|header, frame_areas| {
                let mut motor = VoxelFrame::new();
                for area in frame_areas {
                    if let Some((place, size)) = areas.place(area.number) {
                        motor.insert(place, area.voxels_in(size).collect());
                    }
                }
                (header, motor)
            });
            match next {
                Ok(Some((header, motor))) => {
                    self.last_heard = Some(Instant::now());
                    self.watch.note(&header, motor)?;
                    self.rewards.confirm(&self.watch);
                }
                Ok(None) => return Ok(()),
                Err(_closed) => return Err(TrainerError::Runtime("the connection to FEAGI ended".to_string())),
            }
        }
    }

    /// An error when a brain that should be running has sent nothing for too long. The link may
    /// come back, so the caller can discard the work in flight and try again.
    fn check_not_silent(&self) -> Result<(), TrainerError> {
        if self.watch.is_paused() {
            return Ok(());
        }
        let (since, limit) = match self.last_heard {
            Some(heard) => (heard, (self.burst_period * SILENT_BURSTS).max(SHORTEST_SILENCE)),
            None => (self.registered_at, FIRST_FRAME_TIMEOUT),
        };
        let silent_for = since.elapsed();
        if silent_for > limit {
            return Err(TrainerError::Transient(format!(
                "FEAGI has sent nothing for {} ms",
                silent_for.as_millis()
            )));
        }
        Ok(())
    }

    /// Waits for a burst to use frame `sequence` or one sent after it here, which holds the same. Resends if lost; a frame FEAGI threw away goes anew without the reward.
    /// While paused, one burst period passes. An error if a running brain doesn't use it, see [`check_waited`].
    fn wait_until_used(&mut self, frame: &VoxelFrame, sequence: u32) -> Result<(), TrainerError> {
        // On a slow link a newer frame is on its way before this one is said to be used
        let first = sequence;
        let mut sequence = sequence;
        let mut sent_at = self.watch.bursts_seen();
        let waits_from = sent_at;
        let started = Instant::now();
        loop {
            self.read_arrived()?;
            if self.watch.has_used(first) {
                return Ok(());
            }
            if self.watch.is_paused() && started.elapsed() >= self.burst_period {
                return Ok(());
            }
            self.check_not_silent()?;
            check_waited(self.watch.bursts_seen() - waits_from, started.elapsed())?;
            let arrived_at = self.watch.arrived_at(sequence);
            // A frame that has just arrived is used by one of the next bursts
            let waits_since = arrived_at.map_or(sent_at, |at| at.max(sent_at));
            if self.watch.bursts_seen() - waits_since >= BURSTS_UNTIL_SENT_AGAIN {
                if self.rewards.is_in_flight() && arrived_at.is_none() {
                    self.send_again(frame, sequence)?;
                } else {
                    sequence = self.publish(frame)?;
                }
                sent_at = self.watch.bursts_seen();
            }
            sleep(self.burst_period / LOOKS_PER_BURST);
        }
    }

    /// If nobody stepped with the held frame, nobody waited for its reward.
    fn wait_for_held_reward(&mut self) -> Result<(), TrainerError> {
        match self.held_sensory.take().filter(|_| self.rewards.is_in_flight()) {
            Some(held) => self.wait_until_used(&held.frame, held.sequence),
            None => Ok(()),
        }
    }

    /// Waits for the next burst. While FEAGI is paused, one burst period passes instead.
    fn wait_one_burst(&mut self) -> Result<(), TrainerError> {
        self.read_arrived()?;
        let seen = self.watch.bursts_seen();
        let started = Instant::now();
        loop {
            sleep(self.burst_period / LOOKS_PER_BURST);
            self.read_arrived()?;
            if self.watch.bursts_seen() > seen {
                return Ok(());
            }
            if self.watch.is_paused() && started.elapsed() >= self.burst_period {
                return Ok(());
            }
            self.check_not_silent()?;
        }
    }

    /// Presents the submitted frame for `ticks` bursts without a gap. If a copy came too late and a
    /// burst had no input, the bursts are counted from that copy on again.
    fn step_with(&mut self, held: &HeldFrame, ticks: u32) -> Result<(), TrainerError> {
        let mut sequence = held.sequence;
        let mut presentation = Presentation::new(ticks);
        while !presentation.is_done() {
            if presentation.has_to_send() {
                sequence = self.publish(&held.frame)?;
            }
            self.wait_until_used(&held.frame, sequence)?;
            presentation.note_burst(self.watch.take_interruption());
        }
        self.samples_interrupted += u32::from(presentation.is_given_up());
        Ok(())
    }

    /// Lets `ticks` bursts pass without input. The first one tells the areas that they are silent,
    /// and brings a reward that waits.
    fn step_in_silence(&mut self, ticks: u32) -> Result<(), TrainerError> {
        let mut silence = if ticks > 0 { self.silence.take() } else { None };
        if ticks > 0 && self.rewards.is_waiting() {
            silence.get_or_insert_default();
        }
        for _burst in 0..ticks {
            match silence.take() {
                Some(frame) => {
                    let sequence = self.publish(&frame)?;
                    self.wait_until_used(&frame, sequence)?;
                }
                None => self.wait_one_burst()?,
            }
        }
        Ok(())
    }
}

impl FeagiRuntime for RemoteFeagiRuntime {
    type SensoryFrame = VoxelFrame;
    type MotorFrame = VoxelFrame;

    fn submit_sensory(&mut self, frame: Self::SensoryFrame) -> Result<(), TrainerError> {
        self.read_arrived()?;
        self.wait_for_held_reward()?;
        let sequence = self.publish(&frame)?;
        self.watch.begin_sample(sequence);
        self.silence = Some(frame.silenced());
        self.held_sensory = Some(HeldFrame { frame, sequence });
        Ok(())
    }

    fn submit_reward(&mut self, signals: &[RewardSignal]) -> Result<(), TrainerError> {
        signals.iter().try_for_each(|signal| self.rewards.add(signal))
    }

    /// A reward that waits goes with a burst of silence.
    fn deliver_waiting_rewards(&mut self) -> Result<(), TrainerError> {
        self.read_arrived()?;
        self.wait_for_held_reward()?;
        if self.rewards.is_waiting() {
            self.step_in_silence(1)?;
        }
        Ok(())
    }

    fn step(&mut self, ticks: u32) -> Result<(), TrainerError> {
        match self.held_sensory.take() {
            Some(held) => self.step_with(&held, ticks),
            None => self.step_in_silence(ticks),
        }
    }

    fn collect_motor(&mut self) -> Result<Option<Self::MotorFrame>, TrainerError> {
        let deadline = Instant::now() + self.motor_collect_timeout;
        loop {
            self.read_arrived()?;
            if let Some(output) = self.watch.take_output() {
                return Ok(Some(output));
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            self.check_not_silent()?;
            sleep(self.motor_poll_interval);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU16;

    use feagi_core::io_units::{SensorUnit, Unit, Voxel};
    use feagi_core::pns::frames::{BrainHeader, BrainState, SensorNote};

    use super::*;

    /// The actions of one step as text: `P` = publish, `W` = wait one burst.
    /// Whether each burst sends the frame first. `interrupted` says it for the bursts in order.
    fn sends(ticks: u32, interrupted: &[bool]) -> (Vec<bool>, Presentation) {
        let mut presentation = Presentation::new(ticks);
        let mut interrupted = interrupted.iter().copied();
        let mut sends = Vec::new();
        while !presentation.is_done() {
            sends.push(presentation.has_to_send());
            presentation.note_burst(interrupted.next().unwrap_or(false));
        }
        (sends, presentation)
    }

    #[test]
    fn a_wait_ends_only_after_enough_bursts_and_enough_time() {
        let long = Duration::from_secs(10);
        assert!(check_waited(59, long * 1_000).is_ok());
        assert!(check_waited(1_000_000, long - Duration::from_millis(1)).is_ok());
        assert!(matches!(check_waited(60, long), Err(TrainerError::Transient(_))));
    }

    #[test]
    fn the_wait_is_said_in_the_unit_that_reads_best() {
        let said = |seconds| in_words(Duration::from_secs(seconds));
        assert_eq!(said(10), "10 seconds");
        assert_eq!(said(720), "12 minutes");
        assert_eq!(said(36_000), "10 hours");
    }

    #[test]
    fn a_frame_is_sent_for_every_burst_of_the_step() {
        assert!(sends(0, &[]).0.is_empty());
        assert_eq!(sends(1, &[]).0, [false]);
        assert_eq!(sends(4, &[]).0, [false, true, true, true]);
    }

    #[test]
    fn an_interrupted_sample_gets_all_its_bursts_without_a_gap() {
        // Interrupted before the third burst, which counts as the first of three
        let (sends, presentation) = sends(3, &[false, false, true]);
        assert_eq!(sends.len(), 5);
        assert!(!presentation.is_given_up());
    }

    #[test]
    fn a_sample_that_is_interrupted_again_and_again_ends() {
        let (sends, presentation) = sends(3, &[true; 100]);
        assert_eq!(sends.len(), MOST_INTERRUPTIONS as usize + 2);
        assert!(presentation.is_given_up());
    }

    /// One Count Input unit in group 2 with one area of 3 channels and depth 4.
    fn areas() -> LiveAreas {
        let unit = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::CountInput))
            .with_group(2)
            .with_channels(NonZeroU16::new(3).unwrap())
            .with_channel_size(0, [1, 1, 4])
            .unwrap();
        let mut registered = heapless::Vec::new();
        registered
            .push(RegisteredArea {
                unit: 0,
                area: 0,
                size: [3, 1, 4],
            })
            .unwrap();
        LiveAreas {
            buffer: vec![0; SENSOR_HEADER_BYTES + (check_units(&[unit]).unwrap() + areas_bytes([1, 1].into_iter())) as usize],
            units: vec![unit],
            registration: AcceptedRegistration {
                units_apart: Default::default(),
                changed_sensors: Default::default(),
                session: NonZeroU32::MIN,
                areas: registered,
                stimulated_areas: heapless::Vec::from_slice(&[[1, 1, 1], [2, 1, 1]]).unwrap(),
                has_death_signal: false,
                time_ms: 0,
                skipped_kinds: 0,
                groups: Default::default(),
                changed_motors: Default::default(),
                deleted_units: 0,
            },
        }
    }

    const HEADER: SensorHeader = SensorHeader {
        session: 1,
        sequence: 1,
        echo_ms: 0,
    };

    fn count_input(group: u16) -> AreaPlace {
        AreaPlace::first_of(Unit::Sensor(SensorUnit::CountInput), group)
    }

    #[test]
    fn a_frame_carries_the_voxels_under_the_number_of_their_area() {
        let mut frame = VoxelFrame::new();
        frame.insert(count_input(2), vec![Voxel::new(2, 0, 3, 0.5)]);
        let mut areas = areas();
        let bytes = areas.write(HEADER, &frame, &[]).unwrap();
        let (_, mut read) = feagi_core::pns::frames::read_sensor_frame(bytes).unwrap();
        let area = read.next().unwrap();
        assert_eq!(area.number, 0);
        let voxels: Vec<_> = area.voxels_in([3, 1, 4]).collect();
        assert_eq!(voxels, vec![Voxel::new(2, 0, 3, 0.5)]);
        assert!(read.next().is_none());
    }

    #[test]
    fn an_area_that_is_not_registered_is_an_error() {
        let mut frame = VoxelFrame::new();
        frame.insert(count_input(0), Vec::new());
        let error = areas().write(HEADER, &frame, &[]).unwrap_err().to_string();
        assert!(error.contains("CountInput group 0"), "{error}");
    }

    #[test]
    fn a_voxel_outside_its_area_is_an_error() {
        let mut frame = VoxelFrame::new();
        frame.insert(count_input(2), vec![Voxel::new(3, 0, 0, 1.0)]);
        let error = areas().write(HEADER, &frame, &[]).unwrap_err().to_string();
        assert!(error.contains("outside 3x1x4"), "{error}");
    }

    fn pleasure(magnitude: f64) -> RewardSignal {
        RewardSignal {
            channel: AffectChannel::Pleasure,
            magnitude,
        }
    }

    fn rewards(channels: &[AffectChannel]) -> LiveRewards {
        LiveRewards::new(channels.to_vec(), RewardTargets::core_affect()).unwrap()
    }

    #[test]
    fn a_reward_goes_with_one_frame_and_every_copy_of_it() {
        let mut rewards = rewards(&[AffectChannel::Pain, AffectChannel::Pleasure]);
        assert_eq!(rewards.areas[..], [*b"___pain_", *b"___pleas"]);
        rewards.add(&pleasure(0.5)).unwrap();
        rewards.add(&pleasure(0.25)).unwrap();

        let mut areas = areas();
        rewards.put_into(1);
        assert!(!rewards.is_waiting());
        // One that comes while the first is on its way waits for the next frame
        rewards.add(&pleasure(0.125)).unwrap();
        for _copy in 0..2 {
            let bytes = areas.write(HEADER, &VoxelFrame::new(), &rewards.carried).unwrap();
            let (_, mut read) = feagi_core::pns::frames::read_sensor_frame(bytes).unwrap();
            // Numbered after the one area of the units
            let area = read.next().unwrap();
            assert_eq!((area.number, area.voxels().collect::<Vec<_>>()), (2, vec![(0, 0.75)]));
            assert!(read.next().is_none());
        }

        rewards.put_into(2);
        assert_eq!(rewards.carried, [0.0, 0.125]);
        rewards.put_into(3);
        assert_eq!(rewards.carried, [0.0, 0.0]);
    }

    fn used(newest: u32) -> MotorWatch {
        let mut watch = MotorWatch::default();
        let header = BrainHeader {
            state: BrainState::Running,
            session: 1,
            burst: 1,
            sensor_note: SensorNote::Used(newest),
            refused: None,
            microseconds_between_bursts: 1_000,
            has_motor_values: true,
            time_ms: 0,
        };
        watch.note(&header, VoxelFrame::new()).unwrap();
        watch
    }

    #[test]
    fn a_reward_is_unconfirmed_until_a_burst_used_its_frame() {
        let mut rewards = rewards(&[AffectChannel::Pleasure]);
        rewards.put_into(1);
        assert_eq!(rewards.unconfirmed(), 0);

        rewards.add(&pleasure(1.0)).unwrap();
        rewards.put_into(2);
        rewards.confirm(&used(1));
        assert_eq!(rewards.unconfirmed(), 1);
        rewards.confirm(&used(2));
        assert_eq!(rewards.unconfirmed(), 0);

        // Given up with the next frame, which says nothing about it
        rewards.add(&pleasure(1.0)).unwrap();
        rewards.put_into(3);
        rewards.put_into(4);
        rewards.confirm(&used(4));
        assert_eq!(rewards.unconfirmed(), 1);
    }

    #[test]
    fn a_reward_on_a_channel_that_was_not_registered_is_an_error() {
        assert!(matches!(
            rewards(&[AffectChannel::Pain]).add(&pleasure(1.0)),
            Err(TrainerError::Config(_))
        ));
    }

    #[test]
    fn a_brain_that_is_still_starting_is_worth_another_try() {
        assert!(is_worth_another_try(&ConnectionError::Refused(RegistrationRefusal::BrainNotReady)));
        assert!(!is_worth_another_try(&ConnectionError::Refused(RegistrationRefusal::NoUnits)));
    }
}
