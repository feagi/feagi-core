//! What modulators do in the CPU engine. Their settings and what they remember are in `connectome_basis::modulation`, for every engine

mod levels;
mod step;

pub use levels::{MappingModulation, MemoryModulation, ModulationLevels, ModulatorSignal, NeuronModulation};
pub use step::step_modulator;
