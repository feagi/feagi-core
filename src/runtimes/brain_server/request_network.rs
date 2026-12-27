//! Network: where programs reach this FEAGI Core

use crate::basis::feagi_basis_proc_common::define_request_message_category;
use crate::feagi_interop::transport::zenoh::zenoh_reached_at::ZenohReachedAt;

/// Where others reach one of the servers, as the program that started the brain server knows it
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct AdvertisedAddress {
    /// Name or IP address
    pub host: String,
    pub port: u16,
}

impl AdvertisedAddress {
    /// As it is written in an address: an IPv6 address in brackets before the port
    pub(crate) fn host_and_port(&self) -> String {
        let Self { host, port } = self;
        if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        }
    }
}

/// Where others reach the brain server. The core knows only what listens, not by which name or address it is
/// reached, so the program that starts it says. What it leaves out is reported as not known
#[derive(Clone, Debug, Default)]
pub struct AdvertisedAddresses {
    pub rest_api: Option<AdvertisedAddress>,
    pub zenoh: Option<AdvertisedAddress>,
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
                rest_api: Option<AdvertisedAddress>, "The REST API",
                zenoh: ZenohReachedAt, "Zenoh",
            },
        },
    },
}

/// What a client of Zenoh is told when the program gave no address
const NO_ZENOH_ADDRESS: &str = "Programs can't find FEAGI's live data. Its address wasn't set when FEAGI started";

/// The reply for a brain server reached at `addresses`. `zenoh_listens` is whether its Zenoh takes connections,
/// which the brain server's does over WebSocket only
pub(crate) fn connection_info(addresses: &AdvertisedAddresses, zenoh_listens: bool) -> ReadConnectionInfoFeagiRequestMessageResponse {
    let zenoh = addresses.zenoh.as_ref().filter(|_| zenoh_listens);
    ReadConnectionInfoFeagiRequestMessageResponse {
        rest_api: addresses.rest_api.clone(),
        zenoh: ZenohReachedAt {
            enabled: zenoh_listens,
            host: zenoh.map(|address| address.host.clone()),
            port: zenoh.map(|address| address.port),
            endpoint: zenoh.map(|address| format!("ws/{}", address.host_and_port())),
            note: (zenoh_listens && zenoh.is_none()).then(|| NO_ZENOH_ADDRESS.to_string()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zenoh_that_does_not_listen_is_not_enabled_and_has_no_address() {
        let address = AdvertisedAddress {
            host: "brain.local".to_string(),
            port: 7446,
        };
        let zenoh = connection_info(
            &AdvertisedAddresses {
                rest_api: None,
                zenoh: Some(address),
            },
            false,
        )
        .zenoh;
        assert!(!zenoh.enabled);
        assert_eq!((zenoh.host, zenoh.port, zenoh.endpoint, zenoh.note), (None, None, None, None));
    }
}
