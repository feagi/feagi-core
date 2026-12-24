//! What modulators do in the CPU engine. Their settings and what they remember are in `connectome_basis::modulation`, for every engine

mod levels;
mod step;

pub use levels::{LeakModulation, MappingModulation, MemoryModulation, ModulationLevels, ModulatorSignal};
pub use step::step_modulator;
