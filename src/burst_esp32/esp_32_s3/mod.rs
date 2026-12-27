//! The burst engine of the ESP32-S3. The program must switch on the units for decimals and vectors on its core (`CPENABLE`, bits
//! 0 and 3). Nothing else there may use the vector unit, no interrupt either: its registers aren't saved, so numbers would go wrong

pub mod burst;
pub mod burst_loop;
pub mod connectome;
pub mod edits;
pub mod engine;
#[cfg(all(test, feature = "allow-reshape-edits", feature = "burst-cpu", feature = "embassy"))]
mod engine_matches_burst_cpu_tests;
pub mod input_output;
pub mod memory_pieces;
pub mod memory_plan;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod memory_plan_tests;
pub mod memory_sizes;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod memory_sizes_tests;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod narrowing_tests;
pub mod neuron_block;
pub mod neuron_model_dynamics;
// Not on a chip, also if another crate of its program switches the feature on
#[cfg(all(feature = "allow-reshape-edits", not(target_os = "none")))]
pub mod on_computer;
pub mod potential_loops;
#[cfg(all(test, feature = "allow-reshape-edits"))]
mod saved_brains_tests;
pub mod saving;
mod schedule;
pub mod seeded_random;
pub mod spike_train;
pub mod synapse_dynamics;
#[cfg(all(test, feature = "allow-reshape-edits"))]
#[path = "../../../crates/feagi-connectome/connectome-burst/burst-esp32/tests/common/mod.rs"]
mod test_brains;
#[cfg(esp_32_s3_vector_instructions)]
mod vector_instructions;
