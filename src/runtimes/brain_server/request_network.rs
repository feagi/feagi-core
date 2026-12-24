//! Network: where programs reach this FEAGI. The reply keeps the sections of the old `connection_info`, so that its
//! readers go on working, with what this FEAGI does not have marked as not enabled.
//!
//! A program reads the reply of `GET /v1/network/connection_info` as [`ReadConnectionInfoFeagiRequestMessageResponse`],
//! which needs the feature `alloc` only

use feagi_basis::feagi_basis_proc_common::define_request_message_category;

/// Where others reach one of the servers, as the program that started the brain server knows it
#[derive(Clone, Debug)]
pub struct AdvertisedAddress {
    /// Name or IP address
    pub host: String,
    pub port: u16,
}

/// Where others reach the brain server. The core knows only what listens, not by which name or address it is
/// reached, so the program that starts it says. What it leaves out is reported as not known
#[derive(Clone, Debug, Default)]
pub struct AdvertisedAddresses {
    pub rest_api: Option<AdvertisedAddress>,
    pub zenoh: Option<AdvertisedAddress>,
}

/// The REST API
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ApiConnection {
    pub enabled: bool,
    pub base_url: Option<String>,
    pub host: Option<String>,
    pub port: Option<u16>,
    /// Left out if the address is not known or the server has no API documentation pages
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub swagger_url: Option<String>,
}

/// Zenoh, which carries the data streams and connects bodies
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ZenohConnection {
    pub enabled: bool,
    pub host: Option<String>,
    pub port: Option<u16>,
    /// What a Zenoh client dials
    pub endpoint: Option<String>,
    /// Why there is no address
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub note: Option<String>,
}

/// A way to connect that this FEAGI does not have
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct NotOffered {
    pub enabled: bool,
}

/// The data streams of the ways to connect that this FEAGI does not have
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct StreamStatus {
    pub zmq_control_started: bool,
    pub zmq_data_streams_started: bool,
    pub websocket_started: bool,
}

define_request_message_category! {
    category_name: "Network",
    base_path: "v1/network",
    category_description: "Where programs reach this FEAGI",
    read: {
        "ConnectionInfo": {
            path: "connection_info",
            description: "Get the addresses of the REST API and of Zenoh",
            alloc_only: true,
            response: {
                api: ApiConnection, "The REST API",
                zmq: NotOffered, "Not offered",
                websocket: NotOffered, "Not offered",
                shm: NotOffered, "Not offered",
                udp: NotOffered, "Not offered",
                bluetooth: NotOffered, "Not offered",
                stream_status: StreamStatus, "No data stream of the ways that are not offered is started",
                zenoh: ZenohConnection, "Zenoh",
            },
        },
    },
}

#[cfg(feature = "runtime_feagi_design_server")]
/// What a client of Zenoh is told when the program gave no address
const NO_ZENOH_ADDRESS: &str = "FEAGI was not told the address other programs reach it at";

#[cfg(feature = "runtime_feagi_design_server")]
/// An IPv6 address is written in brackets before a port
fn host_and_port(address: &AdvertisedAddress) -> String {
    let AdvertisedAddress { host, port } = address;
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

#[cfg(feature = "runtime_feagi_design_server")]
/// The reply for a brain server reached at `addresses`. `api_documentation_path` is where the server shows its API
/// documentation, if it does
pub(crate) fn connection_info(
    addresses: &AdvertisedAddresses,
    api_documentation_path: Option<&str>,
) -> ReadConnectionInfoFeagiRequestMessageResponse {
    let rest_api = addresses.rest_api.as_ref();
    let base_url = rest_api.map(|address| format!("http://{}", host_and_port(address)));
    let zenoh = addresses.zenoh.as_ref();
    ReadConnectionInfoFeagiRequestMessageResponse {
        api: ApiConnection {
            enabled: true,
            swagger_url: base_url.as_ref().zip(api_documentation_path).map(|(base, path)| format!("{base}{path}")),
            base_url,
            host: rest_api.map(|address| address.host.clone()),
            port: rest_api.map(|address| address.port),
        },
        zmq: NotOffered::default(),
        websocket: NotOffered::default(),
        shm: NotOffered::default(),
        udp: NotOffered::default(),
        bluetooth: NotOffered::default(),
        stream_status: StreamStatus::default(),
        zenoh: ZenohConnection {
            enabled: true,
            host: zenoh.map(|address| address.host.clone()),
            port: zenoh.map(|address| address.port),
            // The brain server's Zenoh listens for WebSocket connections only
            endpoint: zenoh.map(|address| format!("ws/{}", host_and_port(address))),
            note: zenoh.is_none().then(|| NO_ZENOH_ADDRESS.to_string()),
        },
    }
}
