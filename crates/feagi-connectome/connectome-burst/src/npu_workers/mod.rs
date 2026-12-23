
#[cfg(feature = "std")]
/// Simple NPU worker, takes in 1 burst engine at a time
pub mod std_single_engine;
#[cfg(feature = "std")]
mod neuron_io_stage;
#[cfg(feature = "embassy")]
/// The same worker as a part of an Embassy task, for chips
pub mod embassy_single_engine;
#[cfg(feature = "embassy")]
mod embassy_neuron_io_stage;



