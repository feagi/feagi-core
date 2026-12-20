//! How a synapse learns, as plain calculations. Nothing in here knows how an engine stores its synapses,
//! so every burst engine, and synapses that are made while a brain runs, learn by the same rule.
//!
//! Learning does not look at which end fired first. Every burst, a synapse asks if its source and its
//! destination neuron fired within the last few bursts, the [`PlasticityWindow`]:
//!
//! - Both did: its trace goes up by 1
//! - One did: its trace goes down by 1, unless the settings ignore that
//!
//! The trace fades over time. A signal, such as reward, turns what is left of it into a change of the
//! weight. So a reward that comes late still reaches the synapses that were active before it.
//!
//! What an engine does:
//!
//! 1. Once, when an axon bundle is added: [`PlasticityRule::new`]
//! 2. Every burst, per axon bundle: [`PlasticityRule::this_burst`], unless its learning is stopped or its
//!    window is not covered yet
//! 3. Every burst, per synapse: [`PlasticityStep::learn`]
//!
//! Only step 1 needs `exp`. The others add and multiply, and no step allocates.

mod rule;
mod window;

pub use rule::{
    step_size, LearningResult, OneSidedFiring, PlasticityRule, PlasticityRuleError, PlasticityRuleSettings, PlasticityStep, SynapseLearning,
};
pub use window::{FiredInWindow, PlasticityWindow, PlasticityWindowError};
