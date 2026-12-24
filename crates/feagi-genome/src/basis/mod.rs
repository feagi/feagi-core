//! Relates to things not specific to the genome structs themselves. Always imported with this
//! crate. This module is not disabled via features

#[cfg(feature = "std")]
pub mod brain_region;
#[cfg(feature = "std")]
pub mod brain_region_ports;

pub mod cortical_mapping;
pub mod cortical_area;
pub mod cortical_unit;
pub mod error_words;
pub mod modulator;
pub mod old_leak;
pub mod cortical_neuron_arrangement;