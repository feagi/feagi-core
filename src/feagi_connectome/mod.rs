//! The FEAGI connectome: the shared basis of neuron / synapse models and the concrete neuron
//! models (`connectome_basis`), and the burst engines that run them (`connectome_burst`)

#![cfg_attr(not(feature = "std"), no_std)]

// TODO feature gating

pub use connectome_basis;
pub use connectome_burst;
