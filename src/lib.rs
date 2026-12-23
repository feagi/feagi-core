// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

// TODO instead of directly externing crates, we should use named modules and feature gates to more
// properly expose internals


// The REST server's router type nests deeply (one level per route and layer), and the compiler needs
// more than the default depth to lay out its async body
#![recursion_limit = "256"]
#![cfg_attr(not(feature = "std"), no_std)]

#[cfg(feature = "runtime_feagi_design_server")]
pub mod runtimes;
pub extern crate feagi_basis;
pub extern crate feagi_connectome;
#[cfg(feature = "genome")]
pub extern crate feagi_genome;
#[cfg(feature = "genome")]
pub extern crate feagi_interop;
#[cfg(feature = "genome")]
pub extern crate feagi_migrator;

/// What a program on a chip needs of the connectome: the types of a brain, and the engines of the ESP32 family
#[cfg(feature = "burst-esp32")]
pub mod connectome {
    pub use feagi_connectome::connectome_basis;
    pub use feagi_connectome::connectome_burst::burst_esp32;
    #[cfg(feature = "embassy")]
    pub use feagi_connectome::connectome_burst::{burst_basis, npu_workers, worker_commands};
}

/*
picoserve should be spawning the right request type
what is causing all this nesting
proper http error codes
json generator should be static / schemas?
default worker spawner effort (nesting?)
a way to group channels a bit easier? (trait shenanigans?)
 */