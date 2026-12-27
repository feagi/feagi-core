//! Registration types between agents and brains. Redefined here for now, to be moved to a shared
//! crate later

use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::basis::cortical_unit::CorticalUnitSpawnRequest;
use crate::feagi_interop::node::feagi_node_id::FeagiNodeID;
use serde::{Deserialize, Serialize};

/// A human-readable identifier of an agent instance. Up to 16 characters, none of `/ * $ ? #`
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FeagiAgentIdentifier(heapless::String<16>);

impl FeagiAgentIdentifier {
    pub const MAX_LENGTH: usize = 16;

    pub fn try_new(identifier: &str) -> Result<Self, FeagiAgentIdentifierError> {
        if identifier.is_empty() {
            return Err(FeagiAgentIdentifierError::Empty);
        }
        if identifier.bytes().any(|byte| matches!(byte, b'/' | b'*' | b'$' | b'?' | b'#')) {
            return Err(FeagiAgentIdentifierError::InvalidCharacter);
        }
        let identifier = heapless::String::try_from(identifier).map_err(|_| FeagiAgentIdentifierError::TooLong)?;
        Ok(Self(identifier))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum FeagiAgentIdentifierError {
    #[error("Agent identifier must not be empty")]
    Empty,
    #[error("Agent identifier must be at most 16 characters")]
    TooLong,
    #[error("Agent identifier must not contain '/', '*', '$', '?', or '#'")]
    InvalidCharacter,
}

/// Sent by an agent to register with a brain
#[cfg(feature = "alloc")]
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AgentRegistrationRequest {
    pub agent_id: FeagiAgentIdentifier,
    pub agent_node_id: FeagiNodeID,
    pub cortical_units: Vec<CorticalUnitSpawnRequest>,
}

/// The zenoh key of the data of one cortical area
#[cfg(feature = "alloc")]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CorticalAreaStreamKey {
    pub cortical_identifier: CorticalIdentifier,
    pub key: String,
}

/// Where an accepted agent streams its data
#[cfg(feature = "alloc")]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRegistrationResponse {
    /// The agent publishes sensory data on these, one per sensory cortical area
    pub sensory_publish: Vec<CorticalAreaStreamKey>,
    /// The agent subscribes to motor data on these, one per motor cortical area
    pub motor_subscribe: Vec<CorticalAreaStreamKey>,
}

/// A brain's reply to a registration request
#[cfg(feature = "alloc")]
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum AgentRegistrationReply {
    Accepted(AgentRegistrationResponse),
    Rejected(String),
}

/// The key a brain answers registration queries on
#[cfg(feature = "alloc")]
pub fn registration_key(brain_node_id: FeagiNodeID) -> String {
    use crate::feagi_interop::node::feagi_node_id::Base64EncodedFeagiNodeID;
    use crate::basis::feagi_id::base_64::FeagiIDBase64;
    let brain = Base64EncodedFeagiNodeID::from(brain_node_id);
    format!("{}/{}/registration", crate::feagi_interop::transport::zenoh::zenoh_liveliness_path::FEAGI_KEY_ROOT, brain.as_str())
}
