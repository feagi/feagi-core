//! [`FeagiRuntime`] for a live FEAGI, over the network.
//!
//! # Why this is best-effort, not benchmark-grade
//!
//! FEAGI runs on its own clock and can't be single-stepped from outside. FEAGI does send a frame
//! after every burst, and that frame names the newest sensor frame the burst used. So
//! [`FeagiRuntime::step`] counts real bursts: it ends once `ticks` bursts have used the submitted
//! frame. What stays uncertain is a burst that passes between two of these, when the computer or
//! the network is slower than the brain.
//!
//! # Transport
//!
//! A [`Connection`] of `feagi-pns`, the same one an embodiment uses. It registers the units of
//! [`RemoteRuntimeConfig::units`], sends sensor frames and receives a brain frame every burst.
//! FEAGI has no way yet to take a reward from an agent, so rewards are refused.
//!
//! All addresses and timeouts of a run come from [`RemoteRuntimeConfig`].

use std::fmt::Display;
use std::net::SocketAddr;
use std::num::NonZeroU32;
use std::thread::sleep;
use std::time::{Duration, Instant};

use feagi_interop::transport::zenoh::zenoh_configuration::{
    ZenohConfiguration, ZenohConfigurationBuilder,
};
use feagi_io_units::CorticalUnitSpawnRequest;
use feagi_pns::connection::{Connection, ConnectionError};
use feagi_pns::frames::{place_of, FrameWriter, SensorHeader, SENSOR_HEADER_BYTES};
use feagi_pns::registration::{
    check_units, AcceptedRegistration, FeagiAgentIdentifier, RegisteredArea, RegistrationRefusal,
    MAX_UNITS_OF_AGENT,
};

use crate::binding::motor_watch::MotorWatch;
use crate::binding::reward::RewardSignal;
use crate::binding::reward_targets::RewardTargets;
use crate::binding::run_units::unit_name;
use crate::binding::runtime::FeagiRuntime;
use crate::binding::voxel_frame::{AreaPlace, VoxelFrame};
use crate::error::TrainerError;

/// How often a burst period is split when waiting for the next burst, so that a sensor frame is
/// sent early in the burst it follows.
const LOOKS_PER_BURST: u32 = 8;

/// A sensor frame that this many bursts didn't use got lost, and is sent again.
const BURSTS_UNTIL_SENT_AGAIN: u64 = 5;

/// A running brain that sends nothing for this many burst periods is gone.
const SILENT_BURSTS: u32 = 5;

/// Shortest silence that counts as gone, for brains with short bursts.
const SHORTEST_SILENCE: Duration = Duration::from_millis(250);

/// How long the first frame after registering may take.
const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(5);

/// Pause between two tries to register.
const REGISTRATION_RETRY_PAUSE: Duration = Duration::from_millis(100);

/// Connection and timing parameters for [`RemoteFeagiRuntime`].
#[derive(Debug, Clone)]
pub struct RemoteRuntimeConfig {
    /// Where FEAGI's WebSocket server listens.
    pub server: SocketAddr,
    /// Name this agent registers with. A second agent with the same name replaces the first.
    pub agent_name: String,
    /// Every sensor and motor unit the run uses. See [`run_units`](crate::binding::run_units).
    pub units: Vec<CorticalUnitSpawnRequest>,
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

/// Runtime bound to a live FEAGI. Made by [`RemoteFeagiRuntime::connect_and_register`].
///
/// Its frames are [`VoxelFrame`]s, the type every encoder and decoder uses.
pub struct RemoteFeagiRuntime {
    /// `None` after [`RemoteFeagiRuntime::shutdown`].
    connection: Option<Connection>,
    areas: LiveAreas,
    session: NonZeroU32,
    watch: MotorWatch,
    last_sequence: u32,
    /// Frame of the sample, presented on every burst of the next `step`, then silenced.
    held_sensory: Option<HeldFrame>,
    /// The areas of the last sample, without voxels. Sent when a silence step follows, because
    /// an area that holds its last frame would repeat it for one more burst.
    silence: Option<VoxelFrame>,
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

/// Maps any foreign error onto a [`TrainerError::Runtime`].
fn rt<E: Display>(error: E) -> TrainerError {
    TrainerError::Runtime(error.to_string())
}

fn rewards_unsupported() -> TrainerError {
    TrainerError::Unsupported(
        "this FEAGI can't receive rewards from the Trainer yet; use a run without affect rewards"
            .to_string(),
    )
}

/// What a step does, in order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StepAction {
    PublishHeld,
    WaitOneBurst,
}

/// The actions of a step of `ticks` bursts. The held frame is sent again before every burst after
/// the first, whose copy `submit_sensory` has sent. Without a held frame the step only waits.
fn step_actions(holds_frame: bool, ticks: u32) -> impl Iterator<Item = StepAction> {
    (0..ticks).flat_map(move |tick| {
        let publish = (holds_frame && tick > 0).then_some(StepAction::PublishHeld);
        publish
            .into_iter()
            .chain(std::iter::once(StepAction::WaitOneBurst))
    })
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
        Some((
            u16::try_from(number).ok()?,
            self.registration.areas.get(number)?,
        ))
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

    /// Writes a sensor frame. An error when an area isn't registered or a voxel is outside of it.
    fn write(&mut self, header: SensorHeader, frame: &VoxelFrame) -> Result<&[u8], TrainerError> {
        let mut buffer = std::mem::take(&mut self.buffer);
        let written = self.write_into(&mut buffer, header, frame);
        self.buffer = buffer;
        let length = written?;
        Ok(&self.buffer[..length])
    }

    fn write_into(
        &self,
        buffer: &mut [u8],
        header: SensorHeader,
        frame: &VoxelFrame,
    ) -> Result<usize, TrainerError> {
        let mut writer = FrameWriter::new_sensor(buffer, header).map_err(rt)?;
        for (place, voxels) in frame.areas() {
            let (number, area) = self.find(place).ok_or_else(|| {
                TrainerError::Config(format!(
                    "{} is not among the units this run registered",
                    describe(place)
                ))
            })?;
            writer.start_area(number).map_err(rt)?;
            for voxel in voxels {
                let [x, y, z] = voxel.xyz();
                let voxel_place = place_of([x, y, z], area.size).ok_or_else(|| {
                    let [width, height, depth] = area.size;
                    TrainerError::Config(format!(
                        "voxel ({x},{y},{z}) of {} is outside {width}x{height}x{depth}",
                        describe(place)
                    ))
                })?;
                writer
                    .write_voxel(voxel_place, voxel.strength_value())
                    .map_err(rt)?;
            }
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
        .map(|(number, unit)| {
            format!(
                "unit {number} ({} group {})",
                unit_name(unit.unit()),
                unit.group()
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Whether trying again can help: the brain may still be starting.
fn is_worth_another_try(error: &ConnectionError) -> bool {
    matches!(
        error,
        ConnectionError::NoBrainFound
            | ConnectionError::NoReply
            | ConnectionError::Refused(RegistrationRefusal::BrainNotReady)
    )
}

fn network(server: SocketAddr) -> Result<ZenohConfiguration, TrainerError> {
    let mut configuration = ZenohConfigurationBuilder::new();
    configuration.set_ws_client_target(server);
    configuration.build().map_err(rt)
}

impl RemoteFeagiRuntime {
    /// Connects, registers the run's units and waits until FEAGI has accepted them.
    ///
    /// Each unit's areas must be in the loaded genome with the size the unit asks for.
    pub fn connect_and_register(config: RemoteRuntimeConfig) -> Result<Self, TrainerError> {
        let agent = FeagiAgentIdentifier::try_new(&config.agent_name).map_err(|error| {
            TrainerError::Config(format!("agent name '{}': {error}", config.agent_name))
        })?;
        let area_bytes =
            check_units(&config.units).map_err(|error| TrainerError::Config(error.to_string()))?;
        let area_bytes = usize::try_from(area_bytes).map_err(rt)?;
        let units: heapless::Vec<CorticalUnitSpawnRequest, MAX_UNITS_OF_AGENT> =
            config.units.iter().copied().collect();

        let deadline = Instant::now() + config.registration_timeout;
        let connection = loop {
            match Connection::open(network(config.server)?, &agent, &units) {
                Ok(connection) => break connection,
                Err(error) if is_worth_another_try(&error) && Instant::now() < deadline => {
                    sleep(REGISTRATION_RETRY_PAUSE);
                }
                Err(error) => {
                    return Err(TrainerError::Runtime(format!(
                        "could not register {} with FEAGI at {}: {error}",
                        unit_list(&config.units),
                        config.server
                    )))
                }
            }
        };
        let registration = connection.registration().clone();
        Ok(Self {
            session: registration.session,
            areas: LiveAreas {
                units: config.units,
                registration,
                buffer: vec![0; SENSOR_HEADER_BYTES + area_bytes],
            },
            connection: Some(connection),
            watch: MotorWatch::default(),
            last_sequence: 0,
            held_sensory: None,
            silence: None,
            last_heard: None,
            registered_at: Instant::now(),
            burst_period: config.burst_period,
            motor_poll_interval: config.motor_poll_interval,
            motor_collect_timeout: config.motor_collect_timeout,
        })
    }

    /// Always an error: FEAGI has no way yet to take a reward from an agent. Call it before a run
    /// that rewards, so that the run doesn't start.
    pub fn set_reward_targets(&mut self, _targets: RewardTargets) -> Result<(), TrainerError> {
        Err(rewards_unsupported())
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

    /// Sends a sensor frame and returns its number.
    fn publish(&mut self, frame: &VoxelFrame) -> Result<u32, TrainerError> {
        let sequence = self.last_sequence.wrapping_add(1).max(1);
        let header = SensorHeader {
            session: self.session.get(),
            sequence,
        };
        let connection = self.connection.as_ref().ok_or_else(|| {
            TrainerError::Runtime("the connection to FEAGI is closed".to_string())
        })?;
        connection.send_sensor_frame(self.areas.write(header, frame)?);
        self.last_sequence = sequence;
        Ok(sequence)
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
                }
                Ok(None) => return Ok(()),
                Err(_closed) => {
                    return Err(TrainerError::Runtime(
                        "the connection to FEAGI ended".to_string(),
                    ))
                }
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
            Some(heard) => (
                heard,
                (self.burst_period * SILENT_BURSTS).max(SHORTEST_SILENCE),
            ),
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

    /// Waits until a burst has used sensor frame `sequence`, sending `frame` again if it got lost.
    /// While FEAGI is paused, one burst period passes instead.
    fn wait_until_used(&mut self, frame: &VoxelFrame, sequence: u32) -> Result<(), TrainerError> {
        let mut sequence = sequence;
        let mut sent_at = self.watch.bursts_seen();
        let started = Instant::now();
        loop {
            self.read_arrived()?;
            if self.watch.has_used(sequence) {
                return Ok(());
            }
            if self.watch.is_paused() && started.elapsed() >= self.burst_period {
                return Ok(());
            }
            self.check_not_silent()?;
            if self.watch.bursts_seen() - sent_at >= BURSTS_UNTIL_SENT_AGAIN {
                sequence = self.publish(frame)?;
                sent_at = self.watch.bursts_seen();
            }
            sleep(self.burst_period / LOOKS_PER_BURST);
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

    /// Presents the submitted frame for `ticks` bursts.
    fn step_with(&mut self, held: &HeldFrame, ticks: u32) -> Result<(), TrainerError> {
        let mut sequence = held.sequence;
        for action in step_actions(true, ticks) {
            match action {
                StepAction::PublishHeld => sequence = self.publish(&held.frame)?,
                StepAction::WaitOneBurst => self.wait_until_used(&held.frame, sequence)?,
            }
        }
        Ok(())
    }

    /// Lets `ticks` bursts pass without input. The first one tells the areas that they are silent.
    fn step_in_silence(&mut self, ticks: u32) -> Result<(), TrainerError> {
        let mut silence = if ticks > 0 { self.silence.take() } else { None };
        for _burst in step_actions(false, ticks) {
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
        let sequence = self.publish(&frame)?;
        self.watch.begin_sample(sequence);
        self.silence = Some(frame.silenced());
        self.held_sensory = Some(HeldFrame { frame, sequence });
        Ok(())
    }

    fn submit_reward(&mut self, signals: &[RewardSignal]) -> Result<(), TrainerError> {
        if signals.is_empty() {
            return Ok(());
        }
        Err(rewards_unsupported())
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

    use feagi_io_units::{SensorUnit, Unit, Voxel};

    use super::*;

    /// The actions of one step as text: `P` = publish, `W` = wait one burst.
    fn events(holds_frame: bool, ticks: u32) -> String {
        step_actions(holds_frame, ticks)
            .map(|action| match action {
                StepAction::PublishHeld => 'P',
                StepAction::WaitOneBurst => 'W',
            })
            .collect()
    }

    #[test]
    fn held_frame_is_present_on_every_burst_of_the_step() {
        // submit_sensory covers burst 1; the step sends it again before bursts 2..=ticks.
        assert_eq!(events(true, 4), "WPWPWPW");
    }

    #[test]
    fn single_tick_step_publishes_nothing_extra() {
        assert_eq!(events(true, 1), "W");
    }

    #[test]
    fn silence_step_without_held_frame_only_waits() {
        assert_eq!(events(false, 3), "WWW");
    }

    #[test]
    fn zero_ticks_does_nothing() {
        assert_eq!(events(true, 0), "");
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
            buffer: vec![0; SENSOR_HEADER_BYTES + check_units(&[unit]).unwrap() as usize],
            units: vec![unit],
            registration: AcceptedRegistration {
                session: NonZeroU32::MIN,
                areas: registered,
            },
        }
    }

    const HEADER: SensorHeader = SensorHeader {
        session: 1,
        sequence: 1,
    };

    fn count_input(group: u16) -> AreaPlace {
        AreaPlace::first_of(Unit::Sensor(SensorUnit::CountInput), group)
    }

    #[test]
    fn a_frame_carries_the_voxels_under_the_number_of_their_area() {
        let mut frame = VoxelFrame::new();
        frame.insert(count_input(2), vec![Voxel::new(2, 0, 3, 0.5)]);
        let mut areas = areas();
        let bytes = areas.write(HEADER, &frame).unwrap();
        let (_, mut read) = feagi_pns::frames::read_sensor_frame(bytes).unwrap();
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
        let error = areas().write(HEADER, &frame).unwrap_err().to_string();
        assert!(error.contains("CountInput group 0"), "{error}");
    }

    #[test]
    fn a_voxel_outside_its_area_is_an_error() {
        let mut frame = VoxelFrame::new();
        frame.insert(count_input(2), vec![Voxel::new(3, 0, 0, 1.0)]);
        let error = areas().write(HEADER, &frame).unwrap_err().to_string();
        assert!(error.contains("outside 3x1x4"), "{error}");
    }

    #[test]
    fn a_brain_that_is_still_starting_is_worth_another_try() {
        assert!(is_worth_another_try(&ConnectionError::Refused(
            RegistrationRefusal::BrainNotReady
        )));
        assert!(!is_worth_another_try(&ConnectionError::Refused(
            RegistrationRefusal::NoUnits
        )));
    }
}
