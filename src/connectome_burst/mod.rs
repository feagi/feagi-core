//! Burst engines, which run a connectome on a given kind of hardware. Each engine is a sub crate
//! toggled by a feature of the same name


pub mod npu_workers;
pub mod worker_commands;

/// Allow access to burst basis // TODO restrict some aspects maybe?
pub(crate) use crate::burst_basis;

mod timing;

#[cfg(feature = "burst-cpu")]
/// Running the FEAGI neural model on the CPU. This module contains various engines to do that for
/// various CPUS (single vs multithreaded, various SIMD instructions)
pub(crate) use crate::burst_cpu;

#[cfg(feature = "burst-esp32")]
/// Running the FEAGI neural model on the ESP32 family of SOCs
pub(crate) use crate::burst_esp32;
