//! The zenoh worker over websocket on localhost: announcing itself, and being reached.

#![cfg(all(feature = "std", feature = "transport_ws"))]

use std::net::SocketAddr;
use std::time::{Duration, Instant};

use feagi_basis::parallelism::block_on_thread;
use feagi_basis::parallelism::feagi_channel::base_channels::base_channels::FeagiChannelTransmitter;
use feagi_basis::parallelism::feagi_channel::base_channels::implementations::alloc_channels::FeagiChannelAllocBuilder;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use feagi_interop::node::feagi_node_flags::FeagiNodeFlags;
use feagi_interop::node::feagi_role::{FeagiRole, FeagiRoles};
use feagi_interop::transport::zenoh::zenoh_configuration::{ZenohConfigurationBuilder, ZenohConfigurationError};
use feagi_interop::transport::zenoh::zenoh_liveliness_path::{FeagiNodeLivelinessPath, FeagiNodeLivelinessPathConfigurables};
use feagi_interop::transport::zenoh::zenoh_published_stream::ZenohPublishedStream;
use feagi_interop::transport::zenoh::zenoh_visualization_key::neuron_visualization_key;
use feagi_interop::transport::zenoh::zenoh_worker_builder::ZenohWorkerBuilder;
use feagi_interop::transport::zenoh::zenoh_worker_requests::ZenohItem;
use zenoh::Wait;

/// A localhost address nothing is listening on
fn free_address() -> SocketAddr {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral port");
    listener.local_addr().expect("ephemeral port address")
}

fn flags(role: FeagiRole) -> FeagiNodeFlags {
    let mut roles = FeagiRoles::new();
    roles.set_role(role, true);
    let mut flags = FeagiNodeFlags::new();
    flags.set_roles(roles);
    flags
}

/// A plain zenoh client connected to `address` over websocket, with scouting off
fn plain_client(address: SocketAddr) -> zenoh::Session {
    let mut config = zenoh::Config::default();
    config.insert_json5("mode", "\"client\"").unwrap();
    config.insert_json5("connect/endpoints", &format!("[\"ws/{address}\"]")).unwrap();
    config.insert_json5("scouting/multicast/enabled", "false").unwrap();
    zenoh::open(config).wait().expect("plain client connects to the worker")
}

/// Every liveliness key under `feagi` the session can see
fn liveliness_keys(session: &zenoh::Session) -> Vec<String> {
    let replies = session.liveliness().get("feagi/**").wait().expect("liveliness query");
    let mut keys = Vec::new();
    while let Ok(reply) = replies.recv() {
        if let Ok(sample) = reply.result() {
            keys.push(sample.key_expr().as_str().to_string());
        }
    }
    keys
}

/// Queries the liveliness keys until they satisfy `condition`. A token reaches the other sessions
/// shortly after the worker that declared or withdrew it returns, so a single query can be too early
fn wait_for_liveliness_keys(session: &zenoh::Session, condition: impl Fn(&[String]) -> bool) {
    const TIMEOUT: Duration = Duration::from_secs(10);
    let start = Instant::now();
    loop {
        let keys = liveliness_keys(session);
        if condition(&keys) {
            return;
        }
        assert!(start.elapsed() < TIMEOUT, "keys seen after {TIMEOUT:?}: {keys:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn nothing_enabled_is_rejected() {
    let error = ZenohConfigurationBuilder::new().build().expect_err("nothing enabled");
    assert!(matches!(error, ZenohConfigurationError::NothingEnabled));
}

#[test]
fn server_announces_itself_and_clients_can_reach_it() {
    let address = free_address();

    let mut server_configuration = ZenohConfigurationBuilder::new();
    server_configuration.set_ws_server_bind(address);
    let server_builder = ZenohWorkerBuilder::new(server_configuration.build().unwrap(), flags(FeagiRole::FeagiBrainDesignerMode));
    let server_id = server_builder.feagi_node_id();
    let (mut server, ()) = server_builder.build_worker(&FeagiStdThreadSpawner, None).expect("server worker starts");

    // A plain client sees the server's token, with the flags it was built with
    let observer = plain_client(address);
    let server_path = FeagiNodeLivelinessPathConfigurables::new(server_id);
    wait_for_liveliness_keys(&observer, |keys| {
        let server_flags: Vec<_> = keys.iter().filter_map(|key| FeagiNodeLivelinessPath::parse_key(&server_path, key)).collect();
        server_flags == vec![flags(FeagiRole::FeagiBrainDesignerMode)]
    });

    // A client worker connects through the server, and its token is seen too
    let mut client_configuration = ZenohConfigurationBuilder::new();
    client_configuration.set_ws_client_target(address);
    let client_builder = ZenohWorkerBuilder::new(client_configuration.build().unwrap(), flags(FeagiRole::FeagiViewerEditor));
    let client_path = FeagiNodeLivelinessPathConfigurables::new(client_builder.feagi_node_id());
    let (mut client, ()) = client_builder.build_worker(&FeagiStdThreadSpawner, None).expect("client worker starts");
    wait_for_liveliness_keys(&observer, |keys| {
        keys.iter().any(|key| FeagiNodeLivelinessPath::parse_key(&client_path, key).is_some())
    });

    // Stopping the client withdraws its token
    block_on_thread(client.stop()).expect("client worker stops");
    wait_for_liveliness_keys(&observer, |keys| {
        !keys.iter().any(|key| FeagiNodeLivelinessPath::parse_key(&client_path, key).is_some())
    });

    drop(observer);
    block_on_thread(server.stop()).expect("server worker stops");
    server.join().expect("server worker exits");
    client.join().expect("client worker exits");
}

#[test]
fn client_without_a_server_fails_to_start() {
    let mut configuration = ZenohConfigurationBuilder::new();
    configuration.set_ws_client_target(free_address());
    let result = ZenohWorkerBuilder::new(configuration.build().unwrap(), FeagiNodeFlags::new()).build_worker(&FeagiStdThreadSpawner, None);
    assert!(result.is_err());
}

#[test]
fn stream_is_published_until_the_worker_stops() {
    let address = free_address();
    let mut configuration = ZenohConfigurationBuilder::new();
    configuration.set_ws_server_bind(address);
    let builder = ZenohWorkerBuilder::new(configuration.build().unwrap(), flags(FeagiRole::FeagiBrainDesignerMode));
    let key = neuron_visualization_key(builder.feagi_node_id());

    let (transmitter, receiver) = FeagiChannelAllocBuilder::create_channels(2);
    let stream = ZenohPublishedStream::new(key.as_str().to_string(), receiver, |item: &ZenohItem<u8>| vec![7, item.0.unwrap()]);
    let (mut server, ()) = builder.build_worker(&FeagiStdThreadSpawner, Some(stream)).expect("server worker starts");

    let client = plain_client(address);
    let subscriber = client.declare_subscriber(key.as_str()).wait().expect("subscribed");
    // The worker may take a moment to know of the subscriber, so the first ones can go nowhere
    let mut received = None;
    for item in 0..100u8 {
        transmitter.try_send(ZenohItem(Some(item))).expect("the worker empties the channel");
        if let Ok(Some(sample)) = subscriber.recv_timeout(std::time::Duration::from_millis(50)) {
            received = Some((item, sample.payload().to_bytes().into_owned()));
            break;
        }
    }
    let (item, payload) = received.expect("a published item is received");
    assert_eq!(payload, [7, item]);

    // Commands are still answered, and stopping drops the receiver
    block_on_thread(server.stop()).expect("server worker stops");
    server.join().expect("server worker exits");
    assert!(transmitter.try_send(ZenohItem(Some(0))).is_err());

    // A stream nothing sends to anymore does not keep the worker busy or end it
    let mut configuration = ZenohConfigurationBuilder::new();
    configuration.set_ws_server_bind(free_address());
    let (transmitter, receiver) = FeagiChannelAllocBuilder::create_channels(2);
    drop(transmitter);
    let stream = ZenohPublishedStream::new("feagi/test".to_string(), receiver, |item: &ZenohItem<u8>| vec![item.0.unwrap()]);
    let (mut server, ()) = ZenohWorkerBuilder::new(configuration.build().unwrap(), FeagiNodeFlags::new())
        .build_worker(&FeagiStdThreadSpawner, Some(stream))
        .expect("server worker starts");
    std::thread::sleep(std::time::Duration::from_millis(50));
    block_on_thread(server.stop()).expect("server worker still runs");
}
