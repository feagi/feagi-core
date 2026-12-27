use serde::{Deserialize, Serialize};
use crate::feagi_interop::registration::FeagiAgentIdentifier;

/// The request that si sent for an agent to register to a brain server
#[derive(Clone, Debug, PartialEq, Hash, Serialize, Deserialize)]
pub struct FeagiBrainRegistrationRequest {
    pub agent_id: FeagiAgentIdentifier,
    // TODO configurator (units)
    // TODO type? (trainer,
}




// NOTE: Make use of existing request system?


pub enum FeagiBrainRegistrationResponse {
    // Return paths
}


pub enum FeagiBrainRegistrationResponseErr {

}