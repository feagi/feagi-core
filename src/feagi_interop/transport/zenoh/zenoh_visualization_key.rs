//! The keys a FEAGI brain streams visualization on

use crate::feagi_interop::node::feagi_node_id::{Base64EncodedFeagiNodeID, FeagiNodeID, NUMBER_OF_BASE_64_BYTES_NODE_ID};
use crate::feagi_interop::transport::zenoh::zenoh_liveliness_path::FEAGI_KEY_ROOT;
use crate::basis::feagi_id::base_64::FeagiIDBase64;

const NEURON_VISUALIZATION_KEY_END: &str = "/visualization/neurons";

/// Length of a neuron visualization key
pub const NEURON_VISUALIZATION_KEY_LEN: usize = FEAGI_KEY_ROOT.len() + 1 + NUMBER_OF_BASE_64_BYTES_NODE_ID + NEURON_VISUALIZATION_KEY_END.len();

/// Matches the neuron visualization of every brain
pub const ALL_NEURON_VISUALIZATION_WILDCARD_KEY: &str = "feagi/*/visualization/neurons";

/// The key the brain with this node ID streams which neurons fired on,
/// `feagi/$node_id/visualization/neurons`
pub fn neuron_visualization_key(node_id: FeagiNodeID) -> heapless::String<NEURON_VISUALIZATION_KEY_LEN> {
    let mut key = heapless::String::new();
    let node_id: Base64EncodedFeagiNodeID = node_id.into();
    for part in [FEAGI_KEY_ROOT, "/", node_id.as_str(), NEURON_VISUALIZATION_KEY_END] {
        key.push_str(part).expect("neuron visualization keys are NEURON_VISUALIZATION_KEY_LEN long");
    }
    key
}
