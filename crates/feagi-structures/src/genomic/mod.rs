//! Genomic types and identifiers for FEAGI.
//!
//! Provides core types for identifying and categorizing entities within the genome,
//! including custom, memory, core, sensory, and motor cortical regions.
#![doc = include_str!("../../docs/genomic.md")]

pub mod brain_regions; // Made public for external access
pub mod classifiers;
pub mod cortical_area;
pub mod descriptors;
pub mod feature;
pub mod io_plates;
pub mod modulator;
mod motor_cortical_unit;
mod sensory_cortical_unit;

pub use brain_regions::{BrainRegion, RegionType, ROOT_BRAIN_REGION_NAME};
pub use classifiers::{Classifier, ClassifierMapping};
pub use feature::{supported_features, FeatureKind, UnknownFeature};
pub use modulator::{
    gate_factor, memory_capture_active, memory_forget_demoted_lifespan, memory_forget_loss,
    memory_formation_factor, memory_freeze_active, modulator_signal, multiplicative_factor,
    scale_baseline, summed_reward, validate_instance_fields, validate_spike_train, ModulatorKind,
    ModulatorValidationError,
};
pub use motor_cortical_unit::MotorCorticalUnit;
pub use sensory_cortical_unit::SensoryCorticalUnit;
pub use sensory_cortical_unit::UnitTopology;
pub use sensory_cortical_unit::{
    resolve_sensory_hold_last_frame, SENSORY_HOLD_LAST_FRAME_PROPERTY,
};
