//! What the health check says about the agents, asked of the worker that has them

use crate::basis::parallelism::feagi_channel::recycling::Recyclable;
use crate::basis::parallelism::feagi_channel::request_response_channel::dynamic::{
    FeagiRequestResponseChannelsAllocBackend, FeagiRequesterAlloc, FeagiResponderAlloc,
};

/// How many questions can wait. Whoever asks has one open at a time
const CHANNEL_SLOTS: usize = 1;

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct AgentNumbersQuestion;

/// Of the agents that are connected. Registrations over REST connect nobody
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct AgentNumbers {
    pub(crate) connected: u32,
    /// Another one once programs read other connected agents
    pub(crate) hash: u64,
}

impl Recyclable for AgentNumbersQuestion {
    fn new_for_recycler() -> Self {
        Self
    }
}

impl Recyclable for AgentNumbers {
    fn new_for_recycler() -> Self {
        Self::default()
    }
}

pub(crate) type AgentNumbersRequester = FeagiRequesterAlloc<AgentNumbersQuestion, AgentNumbers>;

/// Held by the worker that has the agents
pub(crate) type AgentNumbersResponder = FeagiResponderAlloc<AgentNumbersQuestion, AgentNumbers>;

pub(crate) fn create_agent_numbers_channels() -> (AgentNumbersRequester, AgentNumbersResponder) {
    FeagiRequestResponseChannelsAllocBackend::create_channels(CHANNEL_SLOTS)
}
