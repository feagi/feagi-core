//! `GET network/connection_info` as the old interface answered it: a section for each way to connect it knew. Its
//! readers go on finding them, with what this FEAGI does not have marked as not enabled

use crate::runtimes::brain_server::request_network::ReadConnectionInfoFeagiRequestMessageResponse;
use crate::feagi_interop::transport::zenoh::zenoh_reached_at::ZenohReachedAt;
use serde::Serialize;

#[derive(Serialize)]
pub(super) struct OldConnectionInfo<'a> {
    api: Api<'a>,
    zmq: NotOffered,
    websocket: NotOffered,
    shm: NotOffered,
    udp: NotOffered,
    bluetooth: NotOffered,
    stream_status: StreamStatus,
    zenoh: &'a ZenohReachedAt,
}

#[derive(Serialize)]
struct Api<'a> {
    enabled: bool,
    base_url: Option<String>,
    host: Option<&'a str>,
    port: Option<u16>,
    /// Left out if the address is not known or the server has no API documentation page
    #[serde(skip_serializing_if = "Option::is_none")]
    swagger_url: Option<String>,
}

#[derive(Default, Serialize)]
struct NotOffered {
    enabled: bool,
}

/// The data streams of the ways to connect that this FEAGI does not have
#[derive(Default, Serialize)]
struct StreamStatus {
    zmq_control_started: bool,
    zmq_data_streams_started: bool,
    websocket_started: bool,
}

#[cfg(feature = "rest_swagger_ui")]
const API_DOCUMENTATION_PATH: Option<&str> = Some(crate::feagi_interop::transport::rest::server::server_basis::SWAGGER_HTML_PATH);
#[cfg(not(feature = "rest_swagger_ui"))]
const API_DOCUMENTATION_PATH: Option<&str> = None;

impl<'a> From<&'a ReadConnectionInfoFeagiRequestMessageResponse> for OldConnectionInfo<'a> {
    fn from(reply: &'a ReadConnectionInfoFeagiRequestMessageResponse) -> Self {
        let rest_api = reply.rest_api.as_ref();
        let base_url = rest_api.map(|address| format!("http://{}", address.host_and_port()));
        Self {
            api: Api {
                enabled: true,
                swagger_url: base_url.as_ref().zip(API_DOCUMENTATION_PATH).map(|(base, path)| format!("{base}{path}")),
                base_url,
                host: rest_api.map(|address| address.host.as_str()),
                port: rest_api.map(|address| address.port),
            },
            zmq: NotOffered::default(),
            websocket: NotOffered::default(),
            shm: NotOffered::default(),
            udp: NotOffered::default(),
            bluetooth: NotOffered::default(),
            stream_status: StreamStatus::default(),
            zenoh: &reply.zenoh,
        }
    }
}
