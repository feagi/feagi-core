//! Where the Zenoh of a node is reached, as the node tells the programs that ask

use alloc::string::String;

/// Zenoh, which carries the data streams and connects bodies
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ZenohReachedAt {
    /// Whether the node listens for Zenoh connections
    pub enabled: bool,
    pub host: Option<String>,
    pub port: Option<u16>,
    /// What a Zenoh client dials
    pub endpoint: Option<String>,
    /// Why there is no address
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub note: Option<String>,
}
