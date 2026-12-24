//! What is stored of how a synapse learns: the settings a genome holds, their checks, and what a synapse keeps.
//! How they are used in a burst belongs to each burst engine

mod rule;
mod window;

pub use rule::{OneSidedFiring, PlasticityRuleError, PlasticityRuleSettings, SynapseLearning};
pub use window::{PlasticityWindow, PlasticityWindowError};
