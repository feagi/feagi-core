//! Defines core structs needed for composable and non-composable burst engines

#![cfg_attr(not(any(feature = "std", test)), no_std)]

#[cfg(feature = "alloc")]
extern crate alloc;

pub mod quantization_levels;
pub mod synapse_models;

// Visualization index types are always available (neuron layouts use them). Only the burst
// visualization data, backed by a heap allocated `BitBatchParDataVector`, requires alloc
pub mod visualization;

pub mod neuron_models;
pub mod neuron_layout;

pub mod modulation;
pub mod spike_train;

#[cfg(feature = "alloc")]
mod zero_size_list_serde;
