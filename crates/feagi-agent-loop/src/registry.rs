//! The agents a brain knows, and the checks on what they send. Plain data: no threads, no network, no clock

use crate::frames::{claimed_sequence, read_sensor_frame, voxel_at, FrameArea, FrameError, SENSOR_HEADER_BYTES};
use crate::registration::{FeagiAgentIdentifier, MAX_AREAS_OF_AGENT, MAX_STIMULATED_AREAS_OF_AGENT};
use alloc::vec::Vec;
use core::num::NonZeroU32;
use feagi_interop::node::feagi_node_id::FeagiNodeID;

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
    id: Option<FeagiAgentIdentifier>,
    node_id: FeagiNodeID,
    session: NonZeroU32,
    areas: Vec<AgentArea<Link>>,
    max_frame_bytes: u64,
    frames_received: u32,
    newest_received: Option<u32>,
    newest_used: Option<u32>,
    refused: Option<(u32, FrameError)>,
}

impl<Link> RegisteredAgent<Link> {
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

    /// The last refused frame since this was last asked
    pub fn take_refused(&mut self) -> Option<(u32, FrameError)> {
        self.refused.take()
    }

    /// Checks a sensor frame whole, then gives each of its areas to `use_area`. Gives its sequence number. A refused
    /// frame is remembered for the next brain frame
    fn receive(&mut self, bytes: &[u8], use_area: impl FnMut(&AgentArea<Link>, FrameArea<'_>)) -> Result<u32, FrameError> {
        let result = self.check_and_use(bytes, use_area);
        if let Err(error) = result {
            self.refused = Some((claimed_sequence(bytes), error));
        }
        result
    }

    fn check_and_use(&mut self, bytes: &[u8], mut use_area: impl FnMut(&AgentArea<Link>, FrameArea<'_>)) -> Result<u32, FrameError> {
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
            use_area(&self.areas[usize::from(frame_area.number)], frame_area);
        }
        self.newest_received = Some(header.sequence);
        self.frames_received = self.frames_received.saturating_add(1);
        Ok(header.sequence)
    }
}

/// If `number` comes after `than`. Both wrap around, so it is right as long as they are less than half a round apart
pub fn is_newer(number: u32, than: u32) -> bool {
    let ahead = number.wrapping_sub(than);
    ahead != 0 && ahead < 1 << 31
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooManyAgents;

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
    pub fn agents(&self) -> &[RegisteredAgent<Link>] {
        &self.agents
    }

    pub fn agents_mut(&mut self) -> impl Iterator<Item = &mut RegisteredAgent<Link>> {
        self.agents.iter_mut()
    }

    pub fn into_agents(self) -> Vec<RegisteredAgent<Link>> {
        self.agents
    }

    /// Adds an agent. One of the same name or on the same node makes room for it, and is given back
    pub fn register(
        &mut self,
        id: Option<FeagiAgentIdentifier>,
        node_id: FeagiNodeID,
        session: NonZeroU32,
        areas: Vec<AgentArea<Link>>,
    ) -> Result<Vec<RegisteredAgent<Link>>, TooManyAgents> {
        let is_replaced = |agent: &RegisteredAgent<Link>| (id.is_some() && agent.id == id) || agent.node_id == node_id;
        if self.agents.iter().filter(|agent| !is_replaced(agent)).count() >= MAX_AGENTS {
            return Err(TooManyAgents);
        }
        let replaced = self.agents.extract_if(.., |agent| is_replaced(agent)).collect();
        let voxels = areas
            .iter()
            .filter(|area| area.direction != AreaDirection::Motor)
            .map(|area| area.size.iter().map(|side| u64::from(*side)).product());
        let max_frame_bytes = SENSOR_HEADER_BYTES as u64 + crate::frames::areas_bytes(voxels);
        self.agents.push(RegisteredAgent {
            id,
            node_id,
            session,
            areas,
            max_frame_bytes,
            frames_received: 0,
            newest_received: None,
            newest_used: None,
            refused: None,
        });
        Ok(replaced)
    }

    pub fn remove_node(&mut self, node_id: FeagiNodeID) -> Option<RegisteredAgent<Link>> {
        let index = self.agents.iter().position(|agent| agent.node_id == node_id)?;
        Some(self.agents.remove(index))
    }

    /// See [`RegisteredAgent::receive`]. Gives the session and sequence number of a frame that was used
    pub fn receive(
        &mut self,
        node_id: FeagiNodeID,
        bytes: &[u8],
        use_area: impl FnMut(&AgentArea<Link>, FrameArea<'_>),
    ) -> Result<(NonZeroU32, u32), ReceiveError> {
        let agent = self
            .agents
            .iter_mut()
            .find(|agent| agent.node_id == node_id)
            .ok_or(ReceiveError::NotRegistered)?;
        let sequence = agent.receive(bytes, use_area).map_err(ReceiveError::Refused)?;
        Ok((agent.session, sequence))
    }

    /// A burst used this frame. Nothing happens if the agent left since
    pub fn mark_used(&mut self, session: NonZeroU32, sequence: u32) {
        if let Some(agent) = self.agents.iter_mut().find(|agent| agent.session == session) {
            agent.newest_used = Some(sequence);
        }
    }
}
