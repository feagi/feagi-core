//! Concrete remote [`FeagiRuntime`] driving a live FEAGI over ZMQ via the `feagi-agent` client
//! (plan Phase 1b).
//!
//! # Why this is best-effort, not benchmark-grade
//!
//! FEAGI is a free-running asynchronous spiking substrate: its burst engine advances on its own
//! clock and cannot be deterministically single-stepped from a client. REST pause/hold halts the burst loop
//! (no bursts, no counter advance) but does not provide stepping. The runtime
//! contract's [`FeagiRuntime::step`] therefore uses a **wall-clock** model (Option A): it waits
//! `ticks × burst_period` to give the brain a consistent integration window, then
//! [`FeagiRuntime::collect_motor`] reads the *freshest* motor frame. The exact number of bursts
//! processed during the wait is not guaranteed. True burst-level reproducibility is deferred to a
//! future embedded runtime (ADR-006).
//!
//! # Transport
//!
//! Pure ZMQ client, no Composer/REST coupling:
//! - Registers over the command/control requester ([`CommandControlAgent`]) to obtain the session
//!   [`AgentID`] and the per-capability data endpoints.
//! - Publishes pre-encoded sensory neurons (and reward stimulation of the run's
//!   [`RewardTargets`]) on the sensory PUSH endpoint as a [`FeagiByteContainer`] holding one `NeuronCategoricalXYZP` structure.
//! - Subscribes to the motor PUB endpoint and decodes the latest `NeuronCategoricalXYZP` frame.
//!
//! All hosts/ports/timeouts come from [`RemoteRuntimeConfig`]; nothing is hardcoded.

use std::fmt::Display;
use std::thread::sleep;
use std::time::{Duration, Instant};

use feagi_agent::clients::{AgentRegistrationStatus, CommandControlAgent};
use feagi_agent::{AgentCapabilities, AgentDescriptor, AuthToken};
use feagi_io::protocol_implementations::zmq::FeagiZmqClientRequesterProperties;
use feagi_io::traits_and_enums::client::{FeagiClientPusher, FeagiClientSubscriber};
use feagi_io::traits_and_enums::shared::FeagiEndpointState;
use feagi_io::AgentID;
use feagi_serialization::FeagiByteContainer;
use feagi_structures::neuron_voxels::xyzp::{
    CorticalMappedXYZPNeuronVoxels, NeuronVoxelXYZPArrays,
};

use crate::binding::reward::RewardSignal;
use crate::binding::reward_targets::RewardTargets;
use crate::binding::runtime::FeagiRuntime;
use crate::error::TrainerError;

/// Connection and timing parameters for [`RemoteFeagiRuntime`].
///
/// Every field is caller-supplied (sourced from the run configuration); the runtime hardcodes no
/// hosts, ports, or timeouts.
#[derive(Debug, Clone)]
pub struct RemoteRuntimeConfig {
    /// ZMQ endpoint of FEAGI's agent registration (command/control) socket, e.g.
    /// `tcp://<host>:<port>`.
    pub registration_endpoint: String,
    /// Agent descriptor manufacturer field.
    pub manufacturer: String,
    /// Agent descriptor name field.
    pub agent_name: String,
    /// Agent descriptor version field.
    pub agent_version: u32,
    /// Authentication token presented at registration.
    pub auth_token: [u8; 32],
    /// Wall-clock duration that one burst tick represents (i.e. `1 / burst_frequency`). Used by
    /// [`FeagiRuntime::step`] to size the integration wait.
    pub burst_period: Duration,
    /// Poll cadence while waiting for the registration response.
    pub registration_poll_interval: Duration,
    /// Hard deadline for completing registration.
    pub registration_timeout: Duration,
    /// Poll cadence while waiting for a motor frame in [`FeagiRuntime::collect_motor`].
    pub motor_poll_interval: Duration,
    /// Hard deadline for receiving at least one motor frame in [`FeagiRuntime::collect_motor`].
    pub motor_collect_timeout: Duration,
}

/// Remote runtime bound to a live FEAGI instance over ZMQ.
///
/// Construct it with [`RemoteFeagiRuntime::connect_and_register`]. `SensoryFrame` and `MotorFrame`
/// are [`CorticalMappedXYZPNeuronVoxels`] — the same type produced by the population encoder and
/// consumed by the class decoder — so the runtime slots directly into the binding pipeline.
pub struct RemoteFeagiRuntime {
    command_agent: CommandControlAgent,
    agent_id: AgentID,
    sensory_pusher: Box<dyn FeagiClientPusher>,
    motor_subscriber: Box<dyn FeagiClientSubscriber>,
    send_buffer: FeagiByteContainer,
    recv_buffer: FeagiByteContainer,
    motor_buffer: CorticalMappedXYZPNeuronVoxels,
    /// Last submitted sensory frame; re-published every burst of the next `step`, then dropped.
    held_sensory: Option<CorticalMappedXYZPNeuronVoxels>,
    /// Reward stimulation not yet sent. FEAGI's sensory receiver keeps only the newest of the
    /// frames that queue up between two of its polls, and the next sensory frame follows a reward
    /// within microseconds, so a reward frame of its own would be replaced before the burst loop
    /// sees it. It rides in the next outgoing frame instead (see [`merge_reward_into`]).
    pending_reward: Option<CorticalMappedXYZPNeuronVoxels>,
    increment: u16,
    /// Areas each affect channel stimulates. Core affect areas until
    /// [`RemoteFeagiRuntime::set_reward_targets`] names reward modulators.
    reward_targets: RewardTargets,
    burst_period: Duration,
    motor_poll_interval: Duration,
    motor_collect_timeout: Duration,
}

/// Maps any foreign error (agent/network/serialization) onto a [`TrainerError::Runtime`].
fn rt<E: Display>(error: E) -> TrainerError {
    TrainerError::Runtime(error.to_string())
}

/// Maps a transport failure toward FEAGI (heartbeat or sensory publish) onto a
/// [`TrainerError::Transient`]: the link may come back, so the caller can discard the work in
/// flight and try again.
fn transient<E: Display>(error: E) -> TrainerError {
    TrainerError::Transient(error.to_string())
}

/// Waits `ticks` burst periods, re-publishing `held` at the start of every burst after the
/// first (the first burst's copy was published by `submit_sensory`). With no held frame the
/// step only waits.
fn present_held_frame<F>(
    held: Option<&F>,
    ticks: u32,
    mut publish: impl FnMut(&F) -> Result<(), TrainerError>,
    mut wait_one_burst: impl FnMut(),
) -> Result<(), TrainerError> {
    for tick in 0..ticks {
        if tick > 0 {
            if let Some(frame) = held {
                publish(frame)?;
            }
        }
        wait_one_burst();
    }
    Ok(())
}

/// Returns `frame` with every voxel of `reward` added to its area. The held sensory frame is
/// re-published every burst, so the reward is merged into a copy that is sent once.
fn merge_reward_into(
    frame: &CorticalMappedXYZPNeuronVoxels,
    reward: &CorticalMappedXYZPNeuronVoxels,
) -> CorticalMappedXYZPNeuronVoxels {
    let mut merged = frame.clone();
    add_voxels(&mut merged, reward);
    merged
}

/// Appends every voxel of `extra` to the same area of `target`, creating missing areas.
fn add_voxels(target: &mut CorticalMappedXYZPNeuronVoxels, extra: &CorticalMappedXYZPNeuronVoxels) {
    for cortical_id in extra.keys() {
        let Some(voxels) = extra.get_neurons_of(cortical_id) else {
            continue;
        };
        if !target.contains_cortical_id(cortical_id) {
            target.insert(*cortical_id, NeuronVoxelXYZPArrays::new());
        }
        let area = target
            .get_neurons_of_mut(cortical_id)
            .expect("area was just inserted");
        for voxel in voxels.iter() {
            area.push(&voxel);
        }
    }
}

impl RemoteFeagiRuntime {
    /// Registers with FEAGI and connects the sensory (PUSH) and motor (SUB) data sockets.
    ///
    /// Requests the `SendSensorData` and `ReceiveMotorData` capabilities, blocks (polling at
    /// `registration_poll_interval`) until the server returns the session id and endpoints or
    /// `registration_timeout` elapses, then opens both data sockets.
    pub fn connect_and_register(config: RemoteRuntimeConfig) -> Result<Self, TrainerError> {
        let requester_properties =
            FeagiZmqClientRequesterProperties::new(&config.registration_endpoint).map_err(rt)?;
        let mut command_agent = CommandControlAgent::new(Box::new(requester_properties));
        command_agent.request_connect().map_err(rt)?;

        let descriptor = AgentDescriptor::new(
            &config.manufacturer,
            &config.agent_name,
            config.agent_version,
        )
        .map_err(rt)?;
        command_agent
            .request_registration(
                descriptor,
                AuthToken::new(config.auth_token),
                vec![
                    AgentCapabilities::SendSensorData,
                    AgentCapabilities::ReceiveMotorData,
                ],
            )
            .map_err(rt)?;

        let registration_deadline = Instant::now() + config.registration_timeout;
        let (agent_id, sensory_endpoint, motor_endpoint) = loop {
            command_agent.poll_for_messages().map_err(rt)?;
            if let AgentRegistrationStatus::Registered(session_id, endpoints) =
                command_agent.registration_status()
            {
                let sensory = endpoints
                    .get(&AgentCapabilities::SendSensorData)
                    .ok_or_else(|| {
                        TrainerError::Runtime(
                            "FEAGI registration returned no SendSensorData endpoint".to_string(),
                        )
                    })?
                    .clone();
                let motor = endpoints
                    .get(&AgentCapabilities::ReceiveMotorData)
                    .ok_or_else(|| {
                        TrainerError::Runtime(
                            "FEAGI registration returned no ReceiveMotorData endpoint".to_string(),
                        )
                    })?
                    .clone();
                break (*session_id, sensory, motor);
            }
            if Instant::now() >= registration_deadline {
                return Err(TrainerError::Runtime(
                    "timed out waiting for FEAGI registration response".to_string(),
                ));
            }
            sleep(config.registration_poll_interval);
        };

        let mut sensory_pusher = sensory_endpoint
            .try_create_boxed_client_pusher_properties()
            .map_err(rt)?
            .as_boxed_client_pusher();
        sensory_pusher.request_connect().map_err(rt)?;

        let mut motor_subscriber = motor_endpoint
            .try_create_boxed_client_subscriber_properties()
            .map_err(rt)?
            .as_boxed_client_subscriber();
        motor_subscriber.request_connect().map_err(rt)?;

        Ok(Self {
            command_agent,
            agent_id,
            sensory_pusher,
            motor_subscriber,
            send_buffer: FeagiByteContainer::new_empty(),
            recv_buffer: FeagiByteContainer::new_empty(),
            motor_buffer: CorticalMappedXYZPNeuronVoxels::new(),
            held_sensory: None,
            pending_reward: None,
            increment: 0,
            reward_targets: RewardTargets::core_affect(),
            burst_period: config.burst_period,
            motor_poll_interval: config.motor_poll_interval,
            motor_collect_timeout: config.motor_collect_timeout,
        })
    }

    /// Routes reward signals to the drivers of the run's reward modulators. The default,
    /// [`RewardTargets::core_affect`], stimulates the core Pain/Pleasure/Fear/Hope areas.
    pub fn set_reward_targets(&mut self, targets: RewardTargets) {
        self.reward_targets = targets;
    }

    /// The session id assigned by FEAGI at registration.
    pub fn agent_id(&self) -> AgentID {
        self.agent_id
    }

    /// Serializes a neuron-voxel frame into the reusable send buffer (tagged with the session id)
    /// and publishes it on the sensory PUSH socket.
    fn publish_neurons(
        &mut self,
        neurons: &CorticalMappedXYZPNeuronVoxels,
    ) -> Result<(), TrainerError> {
        self.send_buffer
            .overwrite_byte_data_with_single_struct_data(neurons, self.increment)
            .map_err(rt)?;
        self.send_buffer
            .set_agent_identifier(self.agent_id)
            .map_err(rt)?;
        self.increment = self.increment.wrapping_add(1);

        match self.sensory_pusher.poll() {
            FeagiEndpointState::ActiveWaiting | FeagiEndpointState::ActiveHasData => {}
            other => {
                return Err(TrainerError::Transient(format!(
                    "sensory pusher is not ready to send (state: {other:?})"
                )));
            }
        }
        self.sensory_pusher
            .publish_data(self.send_buffer.get_byte_ref())
            .map_err(transient)
    }

    /// Deregisters and tears down the command/control socket. Best-effort; errors are returned so
    /// callers may log them.
    pub fn shutdown(&mut self) -> Result<(), TrainerError> {
        self.command_agent.request_deregistration(None).map_err(rt)
    }
}

impl FeagiRuntime for RemoteFeagiRuntime {
    type SensoryFrame = CorticalMappedXYZPNeuronVoxels;
    type MotorFrame = CorticalMappedXYZPNeuronVoxels;

    fn submit_sensory(&mut self, frame: Self::SensoryFrame) -> Result<(), TrainerError> {
        match self.pending_reward.take() {
            Some(reward) => self.publish_neurons(&merge_reward_into(&frame, &reward))?,
            None => self.publish_neurons(&frame)?,
        }
        self.held_sensory = Some(frame);
        Ok(())
    }

    fn submit_reward(&mut self, signals: &[RewardSignal]) -> Result<(), TrainerError> {
        if signals.is_empty() {
            return Ok(());
        }
        // Each signal is a single-spike stimulation of every area its channel targets (core affect
        // areas, or the drivers of the listed reward modulators); repeated signals for one area
        // accumulate as separate voxels.
        let mut affect = CorticalMappedXYZPNeuronVoxels::new();
        for signal in signals {
            for cortical_id in self.reward_targets.cortical_ids_for(signal.channel) {
                if !affect.contains_cortical_id(&cortical_id) {
                    affect.insert(cortical_id, NeuronVoxelXYZPArrays::new());
                }
                affect
                    .get_neurons_of_mut(&cortical_id)
                    .expect("array was just inserted")
                    .push_raw(0, 0, 0, signal.magnitude as f32);
            }
        }
        if affect.is_empty() {
            return Ok(());
        }
        // Sent with the next sensory frame, or at the start of the next step if none comes first.
        match self.pending_reward.as_mut() {
            Some(pending) => add_voxels(pending, &affect),
            None => self.pending_reward = Some(affect),
        }
        Ok(())
    }

    fn step(&mut self, ticks: u32) -> Result<(), TrainerError> {
        // Keep the session alive, then give the free-running brain a wall-clock integration
        // window proportional to the requested ticks (Option A). FEAGI consumes a sensory frame
        // in one burst, so the submitted frame is re-published every burst of this step; a
        // following step (silence gap) publishes nothing.
        self.command_agent.send_heartbeat().map_err(transient)?;
        if let Some(reward) = self.pending_reward.take() {
            // No sensory frame followed the reward: send it alone; a burst period passes before
            // the next frame.
            self.publish_neurons(&reward)?;
        }
        let held = self.held_sensory.take();
        let burst_period = self.burst_period;
        present_held_frame(
            held.as_ref(),
            ticks,
            |frame| self.publish_neurons(frame),
            || sleep(burst_period),
        )
    }

    fn collect_motor(&mut self) -> Result<Option<Self::MotorFrame>, TrainerError> {
        let deadline = Instant::now() + self.motor_collect_timeout;
        let mut received = false;

        loop {
            let state = self.motor_subscriber.poll().clone();
            match state {
                FeagiEndpointState::ActiveHasData => {
                    let bytes = self.motor_subscriber.consume_retrieved_data().map_err(rt)?;
                    self.recv_buffer
                        .try_write_data_by_copy_and_verify(bytes)
                        .map_err(rt)?;
                    // Decode in place; draining continues so we return the freshest frame.
                    if self
                        .recv_buffer
                        .try_update_struct_from_first_found_struct_of_type(&mut self.motor_buffer)
                        .map_err(rt)?
                    {
                        received = true;
                    }
                }
                FeagiEndpointState::ActiveWaiting => {
                    if received {
                        break;
                    }
                    if Instant::now() >= deadline {
                        break;
                    }
                    sleep(self.motor_poll_interval);
                }
                FeagiEndpointState::Errored(error) => {
                    return Err(TrainerError::Runtime(format!(
                        "motor subscriber errored: {error:?}"
                    )));
                }
                FeagiEndpointState::Inactive | FeagiEndpointState::Pending => {
                    if Instant::now() >= deadline {
                        break;
                    }
                    sleep(self.motor_poll_interval);
                }
            }
        }

        if !received {
            return Ok(None);
        }
        Ok(Some(self.motor_buffer.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use feagi_structures::genomic::cortical_area::{CoreCorticalType, CorticalID};

    /// Runs one step and returns the ordered event log: `P` = publish, `W` = wait one burst.
    fn events(held: Option<&u8>, ticks: u32) -> String {
        let log = std::cell::RefCell::new(String::new());
        present_held_frame(
            held,
            ticks,
            |_| {
                log.borrow_mut().push('P');
                Ok(())
            },
            || log.borrow_mut().push('W'),
        )
        .unwrap();
        log.into_inner()
    }

    #[test]
    fn held_frame_is_present_on_every_burst_of_the_step() {
        // submit_sensory covers burst 1; the step re-publishes before bursts 2..=ticks.
        assert_eq!(events(Some(&1), 4), "WPWPWPW");
    }

    #[test]
    fn single_tick_step_publishes_nothing_extra() {
        assert_eq!(events(Some(&1), 1), "W");
    }

    #[test]
    fn silence_step_without_held_frame_only_waits() {
        assert_eq!(events(None, 3), "WWW");
    }

    fn id(core: CoreCorticalType) -> CorticalID {
        core.to_cortical_id()
    }

    fn frame_with(
        core: CoreCorticalType,
        voxels: &[(u32, u32, u32, f32)],
    ) -> CorticalMappedXYZPNeuronVoxels {
        let mut frame = CorticalMappedXYZPNeuronVoxels::new();
        let mut area = NeuronVoxelXYZPArrays::new();
        for (x, y, z, p) in voxels {
            area.push_raw(*x, *y, *z, *p);
        }
        frame.insert(id(core), area);
        frame
    }

    /// Models FEAGI's sensory receiver: of the frames queued between two polls, only the last
    /// one reaches the burst loop.
    fn newest_of_queued(
        queued: &[CorticalMappedXYZPNeuronVoxels],
    ) -> CorticalMappedXYZPNeuronVoxels {
        queued.last().expect("a frame was queued").clone()
    }

    #[test]
    fn reward_merged_into_the_next_sensory_frame_survives_newest_wins_receipt() {
        let sensory = frame_with(CoreCorticalType::Power, &[(0, 0, 0, 1.0)]);
        let reward = frame_with(CoreCorticalType::Pain, &[(0, 0, 0, 0.3)]);
        // Old behavior: reward sent as its own frame right before the next sensory frame.
        let received_old = newest_of_queued(&[reward.clone(), sensory.clone()]);
        assert!(!received_old.contains_cortical_id(&id(CoreCorticalType::Pain)));
        // New behavior: the reward rides in the sensory frame.
        let merged = merge_reward_into(&sensory, &reward);
        let received_new = newest_of_queued(std::slice::from_ref(&merged));
        let pain = received_new
            .get_neurons_of(&id(CoreCorticalType::Pain))
            .expect("pain area present");
        assert_eq!(pain.len(), 1);
        assert_eq!(pain.get_p(0).unwrap(), 0.3);
        assert!(received_new.contains_cortical_id(&id(CoreCorticalType::Power)));
        // The held frame stays reward-free, so later bursts do not repeat the reward.
        assert!(!sensory.contains_cortical_id(&id(CoreCorticalType::Pain)));
    }

    #[test]
    fn merge_appends_to_an_area_the_frame_already_has() {
        let sensory = frame_with(CoreCorticalType::Pain, &[(0, 0, 0, 0.2)]);
        let reward = frame_with(CoreCorticalType::Pain, &[(0, 0, 0, 0.3)]);
        let merged = merge_reward_into(&sensory, &reward);
        assert_eq!(
            merged
                .get_neurons_of(&id(CoreCorticalType::Pain))
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn zero_ticks_does_nothing() {
        assert_eq!(events(Some(&1), 0), "");
    }

    #[test]
    fn transport_failures_toward_feagi_are_transient_and_other_errors_are_not() {
        assert!(matches!(
            transient("socket closed"),
            TrainerError::Transient(message) if message == "socket closed"
        ));
        assert!(matches!(rt("bad frame"), TrainerError::Runtime(_)));
    }

    #[test]
    fn publish_error_stops_the_step() {
        let mut waits = 0;
        let result = present_held_frame(
            Some(&1u8),
            5,
            |_| Err(TrainerError::Runtime("socket closed".to_string())),
            || waits += 1,
        );
        assert!(result.is_err());
        assert_eq!(waits, 1);
    }
}
