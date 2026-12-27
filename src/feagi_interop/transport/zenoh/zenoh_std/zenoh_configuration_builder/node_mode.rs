/// Role of this node in the Zenoh network.
#[derive(Clone, Copy, Debug, Hash)]
pub enum ZenohNodeMode {
    #[cfg(feature = "zenoh")]
    /// Connects directly to other nodes. Encoded as `"peer"`.
    Peer,
    #[cfg(feature = "zenoh")]
    /// Routes between nodes. Encoded as `"router"`.
    Router,
    /// Dials one router or peer. Encoded as `"client"`.
    Client,
}

impl ZenohNodeMode {
    /// Encoded as the JSON string `mode`.
    pub fn as_json_str(self) -> &'static str {
        match self {
            #[cfg(feature = "zenoh")]
            Self::Peer => "peer",
            #[cfg(feature = "zenoh")]
            Self::Router => "router",
            Self::Client => "client",
        }
    }
}

impl Default for ZenohNodeMode {
    #[cfg(feature = "zenoh")]
    fn default() -> Self {
        ZenohNodeMode::Peer
    }

    #[cfg(not(feature = "zenoh"))]
    fn default() -> Self {
        ZenohNodeMode::Client
    }
}
