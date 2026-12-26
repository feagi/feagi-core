//! The ports of tests that start a server.
//!
//! A test must name a port before the server opens it. A port asked of the system and let go again can be handed to another
//! socket in between, and then the server doesn't start. So the ports come from a range the system never hands out by itself
//! (it starts at 49152 on macOS and Windows, at 32768 on Linux), a part of it for each test process.
//!
//! A process claims its part by holding the part's first port open for as long as it runs, so no other test process takes it.
//! The system gives the port back when the process ends.
//!
//! What can still collide: a program that asks for one of these ports by number.


use std::net::{SocketAddr, TcpListener};
use std::sync::atomic::{AtomicU16, Ordering};

const FIRST_PORT: u16 = 20_000;
const PORTS_PER_PROCESS: u16 = 400;
const PARTS: u16 = 30;

pub fn free_address() -> SocketAddr {
    static FIRST: AtomicU16 = AtomicU16::new(0);
    static NEXT: AtomicU16 = AtomicU16::new(0);
    let mut first = FIRST.load(Ordering::Relaxed);
    if first == 0 {
        let claimed = claim_part();
        // Two tests of the process can come here at once. One part is used, and the other stays unused
        first = FIRST.compare_exchange(0, claimed, Ordering::Relaxed, Ordering::Relaxed).map_or_else(|other| other, |_| claimed);
    }
    // Not tried by opening it first: the system can still hold a port for a moment after it was closed, and the server then
    // doesn't start
    let next = NEXT.fetch_add(1, Ordering::Relaxed);
    assert!(next < PORTS_PER_PROCESS - 1, "a test process has {} ports", PORTS_PER_PROCESS - 1);
    // The first port of the part is the claim
    address_of(first + 1 + next)
}

/// The first port of a part that no running test process has
fn claim_part() -> u16 {
    let start = (std::process::id() % u32::from(PARTS)) as u16;
    for step in 0..PARTS {
        let first = FIRST_PORT + (start + step) % PARTS * PORTS_PER_PROCESS;
        if let Ok(claim) = TcpListener::bind(address_of(first)) {
            // Held until the process ends
            std::mem::forget(claim);
            return first;
        }
    }
    panic!("all {PARTS} parts of the test ports are taken");
}

fn address_of(port: u16) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], port))
}
