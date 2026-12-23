//! The burst engine of the ESP32-S3, which can test and copy 4 numbers of 32 bits at once, but adds and multiplies
//! decimals one by one. So its rules take a block of neurons per call, and what a block did is one bit per neuron.
//!
//! A brain is a set of arrays it is handed (`connectome`), and runs on one core. Loops over potentials can run on the vector
//! unit

pub mod burst;
pub mod connectome;
pub mod edits;
pub mod engine;
pub mod neuron_block;
pub mod neuron_model_dynamics;
#[cfg(feature = "alloc")]
pub mod on_computer;
pub mod potential_loops;
pub mod saving;
pub mod seeded_random;
pub mod spike_train;
pub mod synapse_dynamics;
#[cfg(all(feature = "esp-32-s3-vector-instructions", target_arch = "xtensa"))]
mod vector_instructions;
