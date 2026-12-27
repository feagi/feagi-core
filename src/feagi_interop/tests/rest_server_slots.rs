//! That the connections of the std REST server don't hold each other up, and that one that stays silent is
//! let go.
//!
//! Run with:
//! `cargo test --features runtime_feagi_design_server,old-formats --lib feagi_interop::tests::rest_server_slots::`

#![cfg(all(feature = "std", feature = "rest_server"))]

use super::common;
use crate::test_ports as ports;

use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use common::{start_counting_coffee_shop, ShopGroup};
use crate::basis::parallelism::block_on_thread;
use crate::basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use crate::basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use crate::feagi_interop::transport::rest::server::server_basis::RestServerWorkerBuilder;
use crate::feagi_interop::transport::rest::server::server_std::{StdRestServerBuilder, CONNECTION_SLOTS};

const ORDER: &str = "GET /shops/downtown/orders/7 HTTP/1.1\r\nHost: localhost\r\n\r\n";

fn connect(address: &str, sent: &str) -> TcpStream {
    let mut stream = TcpStream::connect(address).expect("server accepts connections");
    stream.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    stream.write_all(sent.as_bytes()).unwrap();
    stream
}

/// What the server sends until it closes
fn answer(mut stream: TcpStream) -> String {
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer
}

#[test]
fn a_waiting_request_and_silent_connections_hold_up_nothing() {
    let address = &ports::free_address().to_string();
    // Its responder is busy while the test holds back the answer: no responder reads this group yet
    let (requesters, responders) = common::ShopRequesters::create_alloc_channel_pairs(4);
    let configurables = Box::leak(Box::new(common::CoffeeShopConfigurables { shop_name: "downtown".try_into().unwrap() }));
    let (mut server, ()) = StdRestServerBuilder::<ShopGroup>::new(address.parse().unwrap())
        .build_worker(&FeagiStdThreadSpawner, (requesters, common::ShopConfigurables { coffee_shop: configurables }))
        .expect("REST server starts");

    let waiting = connect(address, ORDER);
    let silent: Vec<TcpStream> = (0..CONNECTION_SLOTS - 2).map(|_| connect(address, "")).collect();
    let start = Instant::now();
    let short = answer(connect(address, "GET /v1/cortical_area/classifiers HTTP/1.1\r\nHost: localhost\r\n\r\n"));
    assert!(short.starts_with("HTTP/1.1 200 "), "{short}");
    assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());

    drop(silent);
    drop(waiting);
    drop(responders);
    block_on_thread(server.stop()).expect("REST server acknowledges stopping");
    server.join().expect("REST server worker did not panic");
}

#[test]
fn silent_connections_are_let_go_and_a_cut_off_body_is_not_acted_on() {
    let address = &ports::free_address().to_string();
    let (group, configurables, responder_thread, answered) = start_counting_coffee_shop("downtown");
    let (mut server, ()) = StdRestServerBuilder::<ShopGroup>::new(address.parse().unwrap())
        .build_worker(&FeagiStdThreadSpawner, (group, configurables))
        .expect("REST server starts");

    let cut_off = connect(address, "PUT /shops/downtown/stock HTTP/1.1\r\nHost: localhost\r\nContent-Length: 40\r\n\r\n{\"mocha\":5}");
    cut_off.shutdown(Shutdown::Write).unwrap();
    let refused = answer(cut_off);
    assert!(refused.is_empty() || refused.starts_with("HTTP/1.1 400 "), "{refused}");
    assert_eq!(answered.load(Ordering::SeqCst), 0);

    // Every slot taken by a connection that says nothing. The next request gets one once their deadline passes
    let start = Instant::now();
    let silent: Vec<TcpStream> = (0..CONNECTION_SLOTS).map(|_| connect(address, "")).collect();
    let late = answer(connect(address, ORDER));
    assert!(late.starts_with("HTTP/1.1 200 "), "{late}");
    assert!(start.elapsed() >= Duration::from_secs(4), "{:?}", start.elapsed());
    assert!(start.elapsed() < Duration::from_secs(9), "{:?}", start.elapsed());

    // Stopping doesn't wait for an open connection
    let open = connect(address, "");
    let start = Instant::now();
    block_on_thread(server.stop()).expect("REST server acknowledges stopping");
    server.join().expect("REST server worker did not panic");
    assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
    drop((silent, open));
    responder_thread.join().unwrap();
}
