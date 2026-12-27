//! Lowers a [`ZenohConfiguration`] into the config of the std zenoh crate

use super::zenoh_configuration_builder::configuration_builder::ZenohSTDConfigurationBuilder;
use super::zenoh_configuration_builder::connect::ZenohEndpointEntry;
use super::zenoh_configuration_builder::error::ZenohConfigBuildError;
#[cfg(feature = "shared_memory")]
use super::zenoh_configuration_builder::transport::ZenohSharedMemoryTransport;
use crate::transport::zenoh::zenoh_configuration::{ZenohConfiguration, ZenohConfigurationBackend};

/// Lowers a [`ZenohConfiguration`] into a `zenoh::Config`
///
/// The node mode follows from what is enabled. A websocket server alone is a router, as other
/// nodes connect through it. A websocket client alone is a client. Both together is a peer that
/// listens and connects. Everything not enabled is off, including the listeners and scouting
/// zenoh enables by default
pub struct ZenohStdConfigurationBackend;

impl ZenohConfigurationBackend for ZenohStdConfigurationBackend {
    type BackendType = zenoh::Config;
    type BackendError = ZenohConfigBuildError;

    fn build_zenoh_config(config: ZenohConfiguration) -> Result<zenoh::Config, ZenohConfigBuildError> {
        #[cfg_attr(not(feature = "transport_udp"), allow(unused_mut))]
        let mut listen: Vec<_> = config.ws_server_bind().map(ws_endpoint).into_iter().collect();
        #[cfg(feature = "transport_udp")]
        listen.extend(config.udp_server_bind().map(|socket| ZenohEndpointEntry::Locator(format!("udp/{socket}"))));
        let connect = config.ws_client_target().map(|socket| vec![ws_endpoint(socket)]).unwrap_or_default();

        #[cfg_attr(not(feature = "shared_memory"), allow(unused_mut))]
        let mut builder = ZenohSTDConfigurationBuilder::default();
        #[cfg(feature = "shared_memory")]
        builder.set_shared_memory(ZenohSharedMemoryTransport { enabled: config.shared_memory(), ..Default::default() })?;
        let mut node = match (listen.is_empty(), connect.is_empty()) {
            (false, true) => builder.into_router(),
            (true, false) => builder.into_client(),
            _ => builder.into_peer(),
        };
        // Replaces the default listeners of the mode, so only what was enabled is bound
        node.set_listen_endpoints(listen)?;
        node.set_connect_endpoints(connect)?;

        let mut zenoh_config = node.to_zenoh_config()?;
        // TODO move scouting into the json builder. Zenoh scouts by default, which would connect
        // nodes over other transports than the enabled ones
        for key in ["scouting/multicast/enabled", "scouting/gossip/enabled"] {
            zenoh_config
                .insert_json5(key, "false")
                .map_err(|error| ZenohConfigBuildError::Json5(error.to_string()))?;
        }
        // Nothing FEAGI receives is larger, and by default a node could make this one collect a gigabyte
        zenoh_config
            .insert_json5("transport/link/rx/max_message_size", &MAX_RECEIVED_MESSAGE_BYTES.to_string())
            .map_err(|error| ZenohConfigBuildError::Json5(error.to_string()))?;
        if let Some((keys, off_udp)) = config.own_keys() {
            zenoh_config
                .insert_json5("access_control", &only_this_node_writes(keys, off_udp))
                .map_err(|error| ZenohConfigBuildError::Json5(error.to_string()))?;
        }
        Ok(zenoh_config)
    }
}

/// Every link but UDP. The groups must not overlap, as what one of them allows wins over what another denies
const OTHER_LINKS: &str = r#""tcp","tls","quic","serial","unixpipe","unixsock-stream","vsock","ws""#;

/// Zenoh's access rules for [`ZenohConfiguration::set_own_keys`]
fn only_this_node_writes(keys: &str, off_udp: &str) -> String {
    let rule = |id: &str, flow: &str, keys: &str| {
        format!(r#"{{id:"{id}",messages:["put","delete"],flows:["{flow}"],permission:"deny",key_exprs:["{keys}"]}}"#)
    };
    format!(
        r#"{{enabled:true,default_permission:"allow",rules:[{},{}],subjects:[{{id:"udp",link_protocols:["udp"]}},{{id:"other",link_protocols:[{OTHER_LINKS}]}}],policies:[{{rules:["in"],subjects:["udp","other"]}},{{rules:["out"],subjects:["udp"]}}]}}"#,
        rule("in", "ingress", keys),
        rule("out", "egress", off_udp),
    )
}

/// Larger messages are dropped while they are received
pub const MAX_RECEIVED_MESSAGE_BYTES: usize = 64 * 1024 * 1024;

fn ws_endpoint(socket: core::net::SocketAddr) -> ZenohEndpointEntry {
    ZenohEndpointEntry::Locator(format!("ws/{socket}"))
}

#[cfg(all(test, any(feature = "shared_memory", feature = "transport_udp")))]
#[path = "../../../../../../tests/common/ports.rs"]
mod ports;

#[cfg(all(test, feature = "shared_memory"))]
mod tests {
    use super::ports::free_address;
    use super::*;
    use crate::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
    use std::net::SocketAddr;
    use std::time::Duration;
    use zenoh::Wait;

    /// A camera picture of 640 by 480 pixels in colour
    const PICTURE_BYTES: usize = 640 * 480 * 3;

    fn session(client: bool, socket: SocketAddr, shared_memory: bool) -> zenoh::Session {
        let mut configuration = ZenohConfigurationBuilder::new();
        if client {
            configuration.set_ws_client_target(socket);
        } else {
            configuration.set_ws_server_bind(socket);
        }
        configuration.set_shared_memory(shared_memory);
        let configuration = configuration.build().expect("websocket is enabled");
        zenoh::open(ZenohStdConfigurationBackend::build_zenoh_config(configuration).expect("the configuration is valid"))
            .wait()
            .expect("the session opens")
    }

    /// Sends a picture from a client to a server over websocket. Returns whether it arrived in shared memory
    fn arrives_in_shared_memory(server_allows: bool, client_allows: bool) -> bool {
        let socket = free_address();
        let server = session(false, socket, server_allows);
        let subscriber = server.declare_subscriber("feagi/test/picture").wait().expect("a subscriber");
        let client = session(true, socket, client_allows);
        let picture: Vec<u8> = (0..PICTURE_BYTES).map(|index| (index % 251) as u8).collect();
        // Zenoh sets its shared memory up when it is first needed, and the first pictures go over the network
        // meanwhile. The subscription may not have reached the client at first either
        let started = std::time::Instant::now();
        let mut arrived = false;
        while started.elapsed() < Duration::from_secs(3) {
            client.put("feagi/test/picture", picture.clone()).wait().expect("the picture is sent");
            if let Some(sample) = subscriber.recv_timeout(Duration::from_millis(50)).expect("the subscriber is open") {
                assert!(*sample.payload().to_bytes() == picture[..], "the picture arrives as it was sent");
                arrived = true;
                if sample.payload().as_shm().is_some() {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        assert!(arrived, "the picture did not arrive");
        false
    }

    /// A picture the pool of 16 MiB has no room for goes over the network, and so do the ones after a reader that
    /// keeps what it got has filled the pool
    #[test]
    #[cfg_attr(target_os = "linux", ignore = "needs a limit for locked memory above 16 MiB, and is off by default on Linux")]
    fn a_full_pool_falls_back_to_the_network() {
        let socket = free_address();
        let server = session(false, socket, true);
        let subscriber = server.declare_subscriber("feagi/test/picture").wait().expect("a subscriber");
        let client = session(true, socket, true);
        std::thread::sleep(Duration::from_secs(1));
        let send = |bytes: usize, value: u8| {
            client
                .put("feagi/test/picture", vec![value; bytes])
                .congestion_control(zenoh::qos::CongestionControl::Block)
                .wait()
                .expect("the picture is sent");
            let sample = subscriber.recv_timeout(Duration::from_secs(5)).expect("the subscriber is open").expect("it arrives");
            assert!(sample.payload().to_bytes().iter().all(|byte| *byte == value) && sample.payload().len() == bytes);
            sample
        };
        assert!(send(20 << 20, 1).payload().as_shm().is_none(), "larger than the pool");
        let mut kept = Vec::new();
        for value in 0..40 {
            kept.push(send(PICTURE_BYTES, value));
        }
        let in_shared_memory = kept.iter().filter(|sample| sample.payload().as_shm().is_some()).count();
        assert!(in_shared_memory > 0 && in_shared_memory < kept.len(), "{in_shared_memory} of {}", kept.len());
    }

    #[test]
    #[cfg_attr(target_os = "linux", ignore = "needs a limit for locked memory above 16 MiB, and is off by default on Linux")]
    fn a_picture_on_one_computer_goes_through_shared_memory_when_both_sides_allow_it() {
        assert!(arrives_in_shared_memory(true, true));
        assert!(!arrives_in_shared_memory(false, true));
        assert!(!arrives_in_shared_memory(true, false));
    }

    #[test]
    fn shared_memory_is_off_by_default_only_on_linux() {
        let mut configuration = ZenohConfigurationBuilder::new();
        configuration.set_ws_server_bind(free_address());
        let configuration = configuration.build().expect("websocket is enabled");
        assert_eq!(configuration.shared_memory(), cfg!(not(target_os = "linux")));
    }

    /// Sends through shared memory until the program is ended from outside
    #[test]
    #[ignore = "a helper to check by hand what an ended program leaves behind"]
    fn send_until_ended() {
        let socket = free_address();
        let server = session(false, socket, true);
        let subscriber = server.declare_subscriber("feagi/test/picture").wait().expect("a subscriber");
        let client = session(true, socket, true);
        let started = std::time::Instant::now();
        while started.elapsed() < Duration::from_secs(30) {
            client.put("feagi/test/picture", vec![7_u8; PICTURE_BYTES]).wait().expect("the picture is sent");
            if let Ok(Some(sample)) = subscriber.recv_timeout(Duration::from_millis(50)) {
                if sample.payload().as_shm().is_some() {
                    println!("IN_SHARED_MEMORY");
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Measures one picture at a time from one session to another: `SHM=0 PICTURE=6220800 cargo test --release
    /// measure_pictures -- --ignored --nocapture`, with `/usr/bin/time -l` around the test program for processor time
    #[test]
    #[ignore = "a measurement, not a check"]
    fn measure_pictures() {
        let setting = |name: &str, default: usize| std::env::var(name).ok().and_then(|value| value.parse().ok()).unwrap_or(default);
        let shared_memory = setting("SHM", 1) == 1;
        let (bytes, pictures) = (setting("PICTURE", PICTURE_BYTES), setting("PICTURES", 1000));
        let socket = free_address();
        let server = session(false, socket, shared_memory);
        let subscriber = server.declare_subscriber("feagi/test/picture").wait().expect("a subscriber");
        let client = session(true, socket, shared_memory);
        std::thread::sleep(Duration::from_millis(500));
        let picture = vec![7_u8; bytes];
        let (mut in_shared_memory, mut total) = (0, 0_u64);
        let started = std::time::Instant::now();
        for _ in 0..pictures {
            // Dropping under load would end the measurement with no result
            let put = client.put("feagi/test/picture", picture.clone()).congestion_control(zenoh::qos::CongestionControl::Block);
            put.wait().expect("the picture is sent");
            let sample = subscriber.recv_timeout(Duration::from_secs(5)).expect("the subscriber is open").expect("the picture arrives");
            in_shared_memory += usize::from(sample.payload().as_shm().is_some());
            total += sample.payload().to_bytes().iter().map(|byte| u64::from(*byte)).sum::<u64>();
        }
        let each = started.elapsed() / u32::try_from(pictures).expect("few pictures");
        println!("MEASURE shm={shared_memory} bytes={bytes} pictures={pictures} each={each:?} in_shared_memory={in_shared_memory} sum={total}");
    }
}

#[cfg(all(test, feature = "transport_udp"))]
mod udp_tests {
    use super::ports::free_address;
    use super::*;
    use crate::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
    use std::time::Duration;
    use zenoh::Wait;

    /// The keys of what arrives of what `from` puts
    fn arrives(from: &zenoh::Session, at: &zenoh::Session) -> Vec<String> {
        let subscriber = at.declare_subscriber("test/**").wait().expect("a subscriber");
        std::thread::sleep(Duration::from_millis(500));
        from.put("test/own", "a").wait().expect("sent");
        from.put("test/own/state", "a").wait().expect("sent");
        from.put("test/other", "b").wait().expect("sent");
        let mut keys = Vec::new();
        while let Ok(Some(sample)) = subscriber.recv_timeout(Duration::from_millis(500)) {
            keys.push(sample.key_expr().to_string());
        }
        keys
    }

    #[test]
    fn own_keys_stay_off_udp_and_are_taken_from_nobody() {
        let socket = free_address();
        let mut server = ZenohConfigurationBuilder::new();
        server.set_udp_server_bind(socket);
        let mut server = server.build().expect("UDP alone is enough");
        server.set_own_keys("test/own/**", "test/own");
        let server = zenoh::open(ZenohStdConfigurationBackend::build_zenoh_config(server).expect("valid")).wait().expect("opens");
        let board = format!(r#"{{mode:"client",connect:{{endpoints:["udp/{socket}"]}},scouting:{{multicast:{{enabled:false}}}}}}"#);
        let board = zenoh::open(zenoh::Config::from_json5(&board).expect("valid")).wait().expect("connects");
        assert_eq!(arrives(&server, &board), ["test/own/state", "test/other"]);
        assert_eq!(arrives(&board, &server), ["test/other"]);
    }
}
