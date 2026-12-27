//! The FEAGI connectome: the shared basis of neuron / synapse models and the concrete neuron
//! models (`connectome_basis`), and the burst engines that run them (`connectome_burst`)


// TODO feature gating

pub(crate) use crate::connectome_basis;
pub(crate) use crate::connectome_burst;

#[cfg(test)]
mod tests;
