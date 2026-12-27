use crate::basis::parallelism::feagi_channel::base_channels::base_channels::FeagiChannelBuilder;


pub mod parallel_burst_engines;
pub mod shared_structs;
pub mod neuron_model_dynamics;
pub mod modulator_dynamics;
pub mod synapse_cpu_parallel_dynamics;
pub mod spike_train;

#[cfg(test)]
mod tests;
