//! The Zenoh keys of registration and of the frames. Both sides make them from the node IDs, so they are never sent

use core::fmt::Write;
use crate::basis::feagi_id::base_64::FeagiIDBase64;
use crate::feagi_interop::node::feagi_node_id::{Base64EncodedFeagiNodeID, FeagiNodeID, NUMBER_OF_BASE_64_BYTES_NODE_ID};
use crate::feagi_interop::transport::zenoh::zenoh_liveliness_path::FEAGI_KEY_ROOT;

const REGISTRATION: &str = "registration";
const AGENTS: &str = "agents";
const SENSORS: &str = "sensors";
const MOTORS: &str = "motors";
const STATE: &str = "state";

pub const KEY_LEN: usize =
    FEAGI_KEY_ROOT.len() + 1 + NUMBER_OF_BASE_64_BYTES_NODE_ID + 1 + AGENTS.len() + 1 + NUMBER_OF_BASE_64_BYTES_NODE_ID + 1 + MOTORS.len() + 1 + STATE.len();

pub type Key = heapless::String<KEY_LEN>;

fn key(parts: core::fmt::Arguments<'_>) -> Key {
    let mut key = Key::new();
    key.write_fmt(parts).expect("no key is longer than KEY_LEN");
    key
}

/// The key a brain answers registrations on. Another one than `feagi_pns` uses, whose messages differ
pub fn registration_key(brain: FeagiNodeID) -> Key {
    let brain = Base64EncodedFeagiNodeID::from(brain);
    key(format_args!("{FEAGI_KEY_ROOT}/{}/{AGENTS}/{REGISTRATION}", brain.as_str()))
}

/// The key an agent sends its sensor frames to a brain on
pub fn sensor_key(brain: FeagiNodeID, agent: FeagiNodeID) -> Key {
    let (brain, agent) = (Base64EncodedFeagiNodeID::from(brain), Base64EncodedFeagiNodeID::from(agent));
    key(format_args!("{FEAGI_KEY_ROOT}/{}/{AGENTS}/{}/{SENSORS}", brain.as_str(), agent.as_str()))
}

/// Matches the sensor frames of all agents of a brain
pub fn all_sensors_key(brain: FeagiNodeID) -> Key {
    let brain = Base64EncodedFeagiNodeID::from(brain);
    key(format_args!("{FEAGI_KEY_ROOT}/{}/{AGENTS}/*/{SENSORS}", brain.as_str()))
}

/// The key a brain sends the frames with motor values to an agent on
pub fn motor_key(brain: FeagiNodeID, agent: FeagiNodeID) -> Key {
    let (brain, agent) = (Base64EncodedFeagiNodeID::from(brain), Base64EncodedFeagiNodeID::from(agent));
    key(format_args!("{FEAGI_KEY_ROOT}/{}/{AGENTS}/{}/{MOTORS}", brain.as_str(), agent.as_str()))
}

/// Matches all brain frames of all brains and agents. Only a brain writes them
pub const ALL_BRAIN_FRAME_KEYS: &str = "feagi/*/agents/*/motors/**";

/// Matches the frames with motor commands alone
pub const ALL_MOTOR_KEYS: &str = "feagi/*/agents/*/motors";

/// The two keys a brain writes to one agent. A program takes brain frames from these exact keys only: what was put on a
/// wildcard key arrives with that key, and may be anybody's
pub fn brain_frame_keys(brain: FeagiNodeID, agent: FeagiNodeID) -> [Key; 2] {
    [motor_key(brain, agent), state_key(brain, agent)]
}

/// The key of the frames without motor commands, so that those can be kept off a link and the brain's time can't
pub fn state_key(brain: FeagiNodeID, agent: FeagiNodeID) -> Key {
    let (brain, agent) = (Base64EncodedFeagiNodeID::from(brain), Base64EncodedFeagiNodeID::from(agent));
    key(format_args!("{FEAGI_KEY_ROOT}/{}/{AGENTS}/{}/{MOTORS}/{STATE}", brain.as_str(), agent.as_str()))
}

/// Matches all frames any brain sends to an agent, on both keys. One subscription keeps them in order
pub fn motor_key_of_any_brain(agent: FeagiNodeID) -> Key {
    let agent = Base64EncodedFeagiNodeID::from(agent);
    key(format_args!("{FEAGI_KEY_ROOT}/*/{AGENTS}/{}/{MOTORS}/**", agent.as_str()))
}

/// The agent a sensor key is of, or None if it is another key
pub fn agent_of_sensor_key(key: &str) -> Option<FeagiNodeID> {
    let mut segments = key.split('/');
    if segments.next()? != FEAGI_KEY_ROOT {
        return None;
    }
    let _brain = segments.next()?;
    if segments.next()? != AGENTS {
        return None;
    }
    let agent = Base64EncodedFeagiNodeID::try_from_str(segments.next()?).ok()?.to_original();
    (segments.next()? == SENSORS && segments.next().is_none()).then_some(agent)
}
