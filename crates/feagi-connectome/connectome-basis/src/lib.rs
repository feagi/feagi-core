//! Defines core structs needed for composable and non-composable burst engines

pub mod quantization_levels;
pub mod synapse_models;

// Visualization index types are always available (neuron layouts use them). Only the burst
// visualization data, backed by a heap allocated `BitBatchParDataVector`, requires alloc
pub mod visualization;

#[cfg(feature = "alloc")]
pub mod connectivity_generator;

pub mod neuron_models;
pub mod neuron_layout;