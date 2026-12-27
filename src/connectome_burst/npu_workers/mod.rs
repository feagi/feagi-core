
#[cfg(feature = "std")]
/// Simple NPU worker, takes in 1 burst engine at a time
pub mod std_single_engine;
#[cfg(feature = "std")]
mod neuron_io_stage;



