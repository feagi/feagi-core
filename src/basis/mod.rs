//! Common data types and generic structs used around FEAGI.


pub extern crate feagi_basis_proc_common;



// TODO nuke this shit
/// Dependencies reached by generated code, so crates using the macros do not need them directly
#[doc(hidden)]
pub mod __private {
    pub use heapless;
    pub use serde;
    pub use uuid;
    #[cfg(feature = "std")]
    pub use rand;
}

// TODO nuke this shit
/// Used by generated code. Emits the first block when this crate is built with its `alloc`
/// feature, otherwise the block after `else`
#[doc(hidden)]
#[cfg(feature = "alloc")]
macro_rules! __feagi_if_alloc {
    ({ $($alloc:tt)* } else { $($no_alloc:tt)* }) => {
        $($alloc)*
    };
}

/// Used by generated code. Emits the first block when this crate is built with its `alloc`
/// feature, otherwise the block after `else`
#[doc(hidden)]
#[cfg(not(feature = "alloc"))]
macro_rules! __feagi_if_alloc {
    ({ $($alloc:tt)* } else { $($no_alloc:tt)* }) => {
        $($no_alloc)*
    };
}

/// Used by generated code. Emits the first block when this crate is built with its `std`
/// feature, otherwise the block after `else`
#[doc(hidden)]
#[cfg(feature = "std")]
macro_rules! __feagi_if_std {
    ({ $($std:tt)* } else { $($no_std:tt)* }) => {
        $($std)*
    };
}

/// Used by generated code. Emits the first block when this crate is built with its `std`
/// feature, otherwise the block after `else`
#[doc(hidden)]
#[cfg(not(feature = "std"))]
macro_rules! __feagi_if_std {
    ({ $($std:tt)* } else { $($no_std:tt)* }) => {
        $($no_std)*
    };
}

pub mod prelude {
    pub use super::burst_index::BurstIndex;
    pub use super::collections::prelude::*;
    pub use super::feagi_basis_error::FeagiBasisError;
    pub use super::quantization::prelude::*;
}

pub mod collections;
pub mod parallelism;
pub mod quantization;

pub use feagi_basis_error::FeagiBasisError;

pub use burst_index::{BurstIndex, BurstDelta};
mod burst_index;
pub mod capabilities;
mod feagi_basis_error;
pub mod feagi_message;
//pub mod feagi_message_prev;
pub mod misc;
pub mod neurons;
pub mod voxels;
pub mod feagi_id;
pub mod observability;
pub mod target_frequency;
// TODO future UI work, may need its own crate? or maybe not
//pub mod ui_parameters;

pub(crate) use collections::create_wrapped_signed_integer_spatial;
pub(crate) use collections::create_wrapped_unsigned_integer_spatial_dimensions;
pub(crate) use __feagi_if_alloc;
pub(crate) use __feagi_if_std;
pub(crate) use observability::__feagi_log_off;
pub(crate) use observability::feagi_debug;
pub(crate) use observability::feagi_error;
pub(crate) use observability::feagi_info;
pub(crate) use observability::feagi_trace;
pub(crate) use observability::feagi_warn;
pub(crate) use quantization::create_wrapped_quantized_decimal;
pub(crate) use quantization::create_wrapped_quantized_signed_integer;
pub(crate) use quantization::create_wrapped_percentage_signed;
pub(crate) use quantization::create_wrapped_quantized_unsigned_integer;
pub(crate) use quantization::create_wrapped_percentage_unsigned;

#[cfg(test)]
mod tests;
