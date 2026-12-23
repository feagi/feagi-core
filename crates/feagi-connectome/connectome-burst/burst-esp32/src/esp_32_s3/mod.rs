//! The burst engine of the ESP32-S3, which can test and copy 4 numbers of 32 bits at once, but adds and multiplies
//! decimals one by one. So its rules take a block of neurons per call, and what a block did is one bit per neuron.
//!
//! So far it has the rules of neurons and synapses. Loops over potentials can run on the vector unit

pub mod neuron_block;
pub mod neuron_model_dynamics;
pub mod potential_loops;
pub mod seeded_random;
pub mod spike_train;
pub mod synapse_dynamics;
#[cfg(all(feature = "esp-32-s3-vector-instructions", target_arch = "xtensa"))]
mod vector_instructions;
