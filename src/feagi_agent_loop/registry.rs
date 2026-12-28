//! The agents a brain knows, and the checks on what they send. Plain data: no threads, no network, no clock

use crate::feagi_agent_loop::frames::{claimed_sequence, is_newer, is_too_old, read_sensor_frame, voxel_at, FrameArea, FrameError, SensorHeader, SensorNote, BURSTS_AFTER_PAUSE, SENSOR_HEADER_BYTES};
use crate::feagi_agent_loop::registration::{FeagiAgentIdentifier, MAX_AREAS_OF_AGENT, MAX_STIMULATED_AREAS_OF_AGENT};
use alloc::vec::Vec;
use core::num::NonZeroU32;
use crate::feagi_interop::node::agent_uuid::AgentUuidBytes;
use crate::feagi_interop::node::feagi_node_id::FeagiNodeID;

pub const MAX_AGENTS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AreaDirection {
    /// From the agent to the brain
    Sensor,
    /// From the brain to the agent
    Motor,
    /// From the agent to the brain. Every frame adds to what others give, and nothing is held or replaced
    Stimulated,
}

/// An area of an agent. `Link` is whatever the brain needs to find its neurons
#[derive(Debug, Clone)]
pub struct AgentArea<Link> {
    pub direction: AreaDirection,
    pub size: [u32; 3],
    pub link: Link,
}

pub struct RegisteredAgent<Link> {
    uuid: AgentUuidBytes,
    /// A label for people, which more than one agent can have
    id: Option<FeagiAgentIdentifier>,
    node_id: FeagiNodeID,
    session: NonZeroU32,
    areas: Vec<AgentArea<Link>>,
    max_frame_bytes: u64,
    frames_received: u32,
    newest_received: Option<u32>,
    newest_used: Option<u32>,
    refused: Option<(u32, FrameError)>,
    /// The newest frame that arrived and wasn't refused since
    received: Option<u32>,
    /// Bursts, after the brain's own pause, in which brain frames still say what arrived
    says_received: u8,
    /// The newest frame refused for its age, and the time of the first brain frame that said so. Kept until the agent
    /// sends a value set after it read that
    too_old: Option<(u32, Option<u32>)>,
}

impl<Link> RegisteredAgent<Link> {
    pub fn uuid(&self) -> AgentUuidBytes {
        self.uuid
    }

    pub fn id(&self) -> Option<&FeagiAgentIdentifier> {
        self.id.as_ref()
    }

    pub fn node_id(&self) -> FeagiNodeID {
        self.node_id
    }

    pub fn session(&self) -> NonZeroU32 {
        self.session
    }

    pub fn areas(&self) -> &[AgentArea<Link>] {
        &self.areas
    }

    /// Frames of this agent that were not refused, since it registered. It stops at the highest value
    pub fn frames_received(&self) -> u32 {
        self.frames_received
    }

    pub fn newest_used(&self) -> Option<u32> {
        self.newest_used
    }

    /// What a brain frame says of the sensor frames
    pub fn sensor_note(&self) -> SensorNote {
        let received = self.received.filter(|_| self.says_received > 0);
        match (received, self.newest_used) {
            (Some(sequence), _) => SensorNote::Received(sequence),
            (None, Some(sequence)) => SensorNote::Used(sequence),
            (None, None) => SensorNote::Nothing,
        }
    }

    /// The brain stands still by itself, and throws away what arrives. Frames say what arrived until a frame is used,
    /// one is refused for its age, or a few bursts ran
    pub fn paused_by_itself(&mut self) {
        self.says_received = BURSTS_AFTER_PAUSE;
    }

    /// Called after the brain frame of a burst
    pub fn burst_ran(&mut self) {
        self.says_received = self.says_received.saturating_sub(1);
    }

    /// What a brain frame sent at `now_ms` says was refused. A frame that was too old is given every time, the others
    /// once and first, as they would never be heard behind it
    pub fn take_refused(&mut self, now_ms: u32) -> Option<(u32, FrameError)> {
        self.refused.take().or_else(|| self.report_too_old(now_ms))
    }

    /// Only the frame refused for its age, for a brain frame without motor values
    pub fn report_too_old(&mut self, now_ms: u32) -> Option<(u32, FrameError)> {
        let (sequence, reported) = self.too_old.as_mut()?;
        reported.get_or_insert(now_ms);
        Some((*sequence, FrameError::TooOld))
    }

    /// Notes that a frame was too old, on arrival or later
    fn refuse_old(&mut self, sequence: u32) {
        let reported = self.too_old.and_then(|(_, reported)| reported);
        self.too_old = Some((sequence, reported));
        self.says_received = 0;
        // It and those before it never count
        if self.received.is_some_and(|received| !is_newer(received, sequence)) {
            self.received = None;
        }
    }

    /// Checks a sensor frame whole, then gives each of its areas to `use_area`. A refused frame is remembered for the
    /// next brain frame
    fn receive(
        &mut self,
        now_ms: u32,
        period_us: u32,
        bytes: &[u8],
        use_area: impl FnMut(&AgentArea<Link>, FrameArea<'_>, SensorHeader),
    ) -> Result<SensorHeader, FrameError> {
        let result = self.check_and_use(now_ms, period_us, bytes, use_area);
        match result {
            Ok(header) => {
                // Set after the agent read that a frame was too old
                if matches!(self.too_old, Some((_, Some(reported))) if !is_newer(reported, header.echo_ms)) {
                    self.too_old = None;
                }
            }
            Err(FrameError::TooOld) => self.refuse_old(claimed_sequence(bytes)),
            Err(error) => self.refused = Some((claimed_sequence(bytes), error)),
        }
        result
    }

    fn check_and_use(
        &mut self,
        now_ms: u32,
        period_us: u32,
        bytes: &[u8],
        mut use_area: impl FnMut(&AgentArea<Link>, FrameArea<'_>, SensorHeader),
    ) -> Result<SensorHeader, FrameError> {
        if bytes.len() as u64 > self.max_frame_bytes {
            return Err(FrameError::TooLong);
        }
        let (header, areas) = read_sensor_frame(bytes)?;
        if header.session != self.session.get() {
            return Err(FrameError::WrongSession);
        }
        if header.sequence == 0 || self.newest_received.is_some_and(|newest| !is_newer(header.sequence, newest)) {
            return Err(FrameError::OldSequence);
        }
        if is_too_old(now_ms, header.echo_ms, period_us) {
            return Err(FrameError::TooOld);
        }

        const { assert!(MAX_AREAS_OF_AGENT + MAX_STIMULATED_AREAS_OF_AGENT <= u128::BITS as usize) };
        let mut seen = 0u128;
        for frame_area in areas.clone() {
            let area = self.areas.get(usize::from(frame_area.number)).ok_or(FrameError::UnknownArea)?;
            match area.direction {
                AreaDirection::Sensor | AreaDirection::Stimulated => {}
                AreaDirection::Motor => return Err(FrameError::WrongDirection),
            }
            let bit = 1u128 << frame_area.number;
            if seen & bit != 0 {
                return Err(FrameError::AreaTwice);
            }
            seen |= bit;
            // A shorter encoding is of the whole area
            let voxels = || area.size.iter().try_fold(1u32, |voxels, side| voxels.checked_mul(*side));
            if frame_area.places().is_some_and(|places| voxels() != Some(places)) {
                return Err(FrameError::VoxelOutside);
            }
            for (place, strength) in frame_area.voxels() {
                if voxel_at(place, area.size).is_none() {
                    return Err(FrameError::VoxelOutside);
                }
                if !strength.is_finite() {
                    return Err(FrameError::BadStrength);
                }
            }
        }

        for frame_area in areas.clone() {
            use_area(&self.areas[usize::from(frame_area.number)], frame_area, header);
        }
        self.newest_received = Some(header.sequence);
        self.received = Some(header.sequence);
        self.frames_received = self.frames_received.saturating_add(1);
        Ok(header)
    }
}

/// Why an agent is not added. Nothing changes then
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegisterError {
    TooManyAgents,
    /// The same UUID is connected from another node
    AgentElsewhere,
}

/// Why a frame from a node was not used
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiveError {
    /// Nobody to tell about it
    NotRegistered,
    Refused(FrameError),
}

pub struct AgentRegistry<Link> {
    agents: Vec<RegisteredAgent<Link>>,
}

impl<Link> Default for AgentRegistry<Link> {
    fn default() -> Self {
        Self { agents: Vec::new() }
    }
}

impl<Link> AgentRegistry<Link> {
    /// Takes out what a registration of this agent from this node would replace
    pub fn remove_replaced(&mut self, uuid: AgentUuidBytes, node_id: FeagiNodeID) -> Vec<RegisteredAgent<Link>> {
        self.agents.extract_if(.., |agent| agent.uuid == uuid || agent.node_id == node_id).collect()
    }

    pub fn agents(&self) -> &[RegisteredAgent<Link>] {
        &self.agents
    }

    pub fn agents_mut(&mut self) -> impl Iterator<Item = &mut RegisteredAgent<Link>> {
        self.agents.iter_mut()
    }

    pub fn into_agents(self) -> Vec<RegisteredAgent<Link>> {
        self.agents
    }

    /// If the agent of this UUID is connected from another node. `is_away`: whether a node's agent can't be reached
    pub fn is_elsewhere(&self, uuid: AgentUuidBytes, node_id: FeagiNodeID, is_away: impl Fn(FeagiNodeID) -> bool) -> bool {
        self.agents.iter().any(|agent| agent.uuid == uuid && agent.node_id != node_id && !is_away(agent.node_id))
    }

    /// Adds an agent. One of the same UUID or on the same node makes room for it, and is given back. Refused if the UUID
    /// is connected from another node
    pub fn register(
        &mut self,
        uuid: AgentUuidBytes,
        id: Option<FeagiAgentIdentifier>,
        node_id: FeagiNodeID,
        session: NonZeroU32,
        areas: Vec<AgentArea<Link>>,
        is_away: impl Fn(FeagiNodeID) -> bool,
    ) -> Result<Vec<RegisteredAgent<Link>>, RegisterError> {
        if self.is_elsewhere(uuid, node_id, is_away) {
            return Err(RegisterError::AgentElsewhere);
        }
        let is_replaced = |agent: &RegisteredAgent<Link>| agent.uuid == uuid || agent.node_id == node_id;
        if self.agents.iter().filter(|agent| !is_replaced(agent)).count() >= MAX_AGENTS {
            return Err(RegisterError::TooManyAgents);
        }
        let replaced = self.agents.extract_if(.., |agent| is_replaced(agent)).collect();
        let voxels = areas
            .iter()
            .filter(|area| area.direction != AreaDirection::Motor)
            .map(|area| area.size.iter().map(|side| u64::from(*side)).product());
        let max_frame_bytes = SENSOR_HEADER_BYTES as u64 + crate::feagi_agent_loop::frames::areas_bytes(voxels);
        self.agents.push(RegisteredAgent {
            uuid,
            id,
            node_id,
            session,
            areas,
            max_frame_bytes,
            frames_received: 0,
            newest_received: None,
            newest_used: None,
            received: None,
            says_received: 0,
            refused: None,
            too_old: None,
        });
        Ok(replaced)
    }

    pub fn remove_node(&mut self, node_id: FeagiNodeID) -> Option<RegisteredAgent<Link>> {
        let index = self.agents.iter().position(|agent| agent.node_id == node_id)?;
        Some(self.agents.remove(index))
    }

    /// See [`RegisteredAgent::receive`]. Gives the session and header of a frame that was used
    pub fn receive(
        &mut self,
        node_id: FeagiNodeID,
        now_ms: u32,
        period_us: u32,
        bytes: &[u8],
        use_area: impl FnMut(&AgentArea<Link>, FrameArea<'_>, SensorHeader),
    ) -> Result<(NonZeroU32, SensorHeader), ReceiveError> {
        let agent = self
            .agents
            .iter_mut()
            .find(|agent| agent.node_id == node_id)
            .ok_or(ReceiveError::NotRegistered)?;
        let header = agent.receive(now_ms, period_us, bytes, use_area).map_err(ReceiveError::Refused)?;
        Ok((agent.session, header))
    }

    /// A frame that had arrived became too old before the brain could use it
    pub fn refuse_old(&mut self, session: NonZeroU32, sequence: u32) {
        if let Some(agent) = self.agents.iter_mut().find(|agent| agent.session == session) {
            agent.refuse_old(sequence);
        }
    }

    /// A burst used this frame. Nothing happens if the agent left since
    pub fn mark_used(&mut self, session: NonZeroU32, sequence: u32) {
        if let Some(agent) = self.agents.iter_mut().find(|agent| agent.session == session) {
            agent.newest_used = Some(sequence);
            agent.says_received = 0;
        }
    }
}
