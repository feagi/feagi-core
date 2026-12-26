use core::net::SocketAddr;


// TODO scouting options, for now scouting should be disabled
// TODO other transports, for now all other transports should be disabled, only ws for now
pub struct ZenohConfigurationBuilder {
    building_config: ZenohConfiguration
}

impl ZenohConfigurationBuilder {

    pub fn new() -> Self {
        Self {building_config: Default::default()}
    }

    #[cfg(feature = "transport_ws")]
    pub fn set_ws_server_bind(&mut self, socket: SocketAddr) {
        self.building_config.ws_server_bind = Some(socket)
    }

    #[cfg(feature = "transport_ws")]
    pub fn set_ws_client_target(&mut self, socket: SocketAddr) {
        self.building_config.ws_client_target = Some(socket)
    }

    /// Where small boards connect. Nothing protects this link, so bind to this computer only unless the user opens it
    #[cfg(feature = "transport_udp")]
    pub fn set_udp_server_bind(&mut self, socket: SocketAddr) {
        self.building_config.udp_server_bind = Some(socket)
    }

    /// Large payloads go through shared memory to nodes of this computer that allow it too. Off by default on Linux:
    /// a receiver whose limit for locked memory is under Zenoh's pool loses them without an error (Zenoh issue 2788)
    #[cfg(feature = "shared_memory")]
    pub fn set_shared_memory(&mut self, allow_shm: bool) {
        self.building_config.enable_memory_sharing = allow_shm;
    }

    /// Errors with `NothingEnabled` if no way of connecting to other nodes was enabled
    pub fn build(self) -> Result<ZenohConfiguration, ZenohConfigurationError> {
        let config = &self.building_config;
        let nothing_enabled = config.ws_server_bind.is_none() && config.ws_client_target.is_none();
        #[cfg(feature = "transport_udp")]
        let nothing_enabled = nothing_enabled && config.udp_server_bind.is_none();
        if nothing_enabled {
            return Err(ZenohConfigurationError::NothingEnabled);
        }
        Ok(self.building_config)
    }
}

impl Default for ZenohConfigurationBuilder {
    fn default() -> Self {
        Self::new()
    }
}

/// A unified Zenoh configuration struct. Starts with no way of connecting enabled. Use the functions to
/// enable them one by one. Shared memory is the one thing that starts on, where it is built in, except on Linux.
/// Note that rust crate level features can disable certain functionality of zenoh and thus would be disabled here.
#[derive(Clone, Debug)]
pub struct ZenohConfiguration {
    /// TODO We are exposing the internal data structs for the future case where if we serialize
    /// a config that is calling for features that arent enabled, we can return a descript
    /// error later
    ws_server_bind: Option<SocketAddr>,
    ws_client_target: Option<SocketAddr>,
    #[cfg(feature = "shared_memory")]
    enable_memory_sharing: bool,
    #[cfg(feature = "transport_udp")]
    udp_server_bind: Option<SocketAddr>,
    own_keys: Option<(&'static str, &'static str)>,
}

impl Default for ZenohConfiguration {
    fn default() -> Self {
        Self {
            ws_server_bind: None,
            ws_client_target: None,
            #[cfg(feature = "shared_memory")]
            enable_memory_sharing: cfg!(not(target_os = "linux")),
            #[cfg(feature = "transport_udp")]
            udp_server_bind: None,
            own_keys: None,
        }
    }
}

impl ZenohConfiguration {
    /// The socket a websocket server listens on, if enabled
    pub fn ws_server_bind(&self) -> Option<SocketAddr> {
        self.ws_server_bind
    }

    /// The socket of the websocket server to connect to, if enabled
    pub fn ws_client_target(&self) -> Option<SocketAddr> {
        self.ws_client_target
    }

    /// The socket a UDP server listens on, if enabled
    #[cfg(feature = "transport_udp")]
    pub fn udp_server_bind(&self) -> Option<SocketAddr> {
        self.udp_server_bind
    }

    /// `keys` are written by this node only, so what other nodes send on them is dropped. What this node writes on
    /// `off_udp` never leaves over UDP
    pub fn set_own_keys(&mut self, keys: &'static str, off_udp: &'static str) {
        self.own_keys = Some((keys, off_udp));
    }

    /// See [`Self::set_own_keys`]
    pub fn own_keys(&self) -> Option<(&'static str, &'static str)> {
        self.own_keys
    }

    /// Whether large payloads may go through shared memory
    #[cfg(feature = "shared_memory")]
    pub fn shared_memory(&self) -> bool {
        self.enable_memory_sharing
    }
}




/// As there is a std and no-std zenoh crate that use different config structs, this trait unifies
/// the usage of our Zenoh Configuration to become the type of struct the zenoh crate enabled
/// expects
pub(crate) trait ZenohConfigurationBackend {
    /// The type of config /  struct the version of the zenoh crate enabled expects
    type BackendType;
    /// Why the backend could not express the configuration
    type BackendError: core::error::Error;

    fn build_zenoh_config(config: ZenohConfiguration) -> Result<Self::BackendType, Self::BackendError>;
}


#[derive(Debug, thiserror::Error)]
pub enum ZenohConfigurationError {
    #[error("Failed To Build Configuration!")]
    FailedToBuildConfiguration,
    #[error("No way of connecting to other nodes was enabled!")]
    NothingEnabled,
    // TODO flesh this out
}