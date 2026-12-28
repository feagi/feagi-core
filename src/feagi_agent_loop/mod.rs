//! What connects bodies to FEAGI brains: how an agent registers, the frames sensor and motor data travel in, and
//! the two sides of the connection. The types and frames need neither `std` nor a heap, so a chip can use them

// A refusal holds every area that does not fit, and without a heap there is nowhere else to put them
#![allow(clippy::result_large_err)]


pub mod agent_loop;
pub mod burst_count;
pub mod description;
pub mod frames;
pub mod keys;
pub mod motion;
pub mod motor_gate;
pub mod motor_units;
pub mod registration;
pub mod safe_stop;

#[cfg(feature = "alloc")]
pub mod registry;

#[cfg(feature = "zenoh")]
pub mod agent;
#[cfg(feature = "zenoh")]
pub mod connection;

#[cfg(test)]
mod tests;
