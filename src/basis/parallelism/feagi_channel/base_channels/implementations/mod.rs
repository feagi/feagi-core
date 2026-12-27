#[cfg(feature = "embassy")]
pub mod embassy_channels;
#[cfg(feature = "alloc")]
pub mod alloc_channels;

pub mod static_channels;