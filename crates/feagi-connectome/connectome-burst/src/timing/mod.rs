
#[cfg(feature = "std")]
pub mod std_impls;
#[cfg(feature = "embassy")]
pub mod embassy_impls;

// TODO turn some specific implementations to traits

// TODO We may need some traits to handle STD Instant and Embassy Instant, as they do work differently