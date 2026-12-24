use crate::synapse_models::plasticity::window::PlasticityWindow;
use feagi_basis::prelude::QuantizedDecimalUnwrappedTrait;
use serde::{Deserialize, Serialize};

/// What happens to the trace of a synapse while only one of its ends fired within the window.
///
/// Genome files store the variants by position, so new ones go last and the order stays as it is
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OneSidedFiring {
    /// It goes down, so connections whose ends fire apart become weaker
    #[default]
    Weakens,
    /// Nothing
    IsIgnored,
}

/// How the synapses of an axon bundle learn.
///
/// Genome files store the fields by position, so a change of the fields changes the genome file. Their number
/// types are fixed, not quantized: they are what the old genomes hold, the same at every level
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlasticityRuleSettings {
    pub window: PlasticityWindow,
    /// The size of both steps before their multipliers, as genomes hold it
    pub constant: i64,
    /// What `constant` is multiplied by for the step reward raises a weight by, per trace of 1. The step is
    /// 0 if the product is 0 or below, and then no weight ever goes up
    pub ltp_multiplier: i8,
    /// What `constant` is multiplied by for the step punishment, or firing apart, lowers a weight by, per trace
    /// of 1. The step is 0 if the product is 0 or below, and then no weight ever goes down
    pub ltd_multiplier: i8,
    /// Scales every change
    pub learning_rate: f32,
    /// How slowly the trace fades. After this many bursts about a third is left. At 0 the trace only
    /// covers the current burst
    pub trace_decay_bursts: u32,
    /// Raising a weight stops here. None for no limit
    pub max_weight: Option<f32>,
    pub one_sided_firing: OneSidedFiring,
    /// For the connections memory areas learn. Those never get weaker from firing apart, and change only
    /// while both ends fired within the window
    pub is_associative: bool,
}

impl PlasticityRuleSettings {
    /// If synapses with weights of quantization `D` can learn by these settings
    pub fn check<D: QuantizedDecimalUnwrappedTrait>(&self) -> Result<(), PlasticityRuleError> {
        if !(self.learning_rate.is_finite() && self.learning_rate > 0.0) {
            return Err(PlasticityRuleError::InvalidLearningRate(self.learning_rate));
        }
        match self.max_weight {
            Some(limit) if !(limit > 0.0 && D::try_from_quantization(limit).is_ok()) => Err(PlasticityRuleError::InvalidMaxWeight(limit)),
            _ => Ok(()),
        }
    }
}

/// What a synapse that learns remembers. Saved with the connectome
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct SynapseLearning<D: QuantizedDecimalUnwrappedTrait> {
    /// How strongly the synapse passes on what its source sends. Never below 0, as if it excites or
    /// inhibits belongs to the axon bundle
    pub weight: D,
    /// How much the two ends recently fired together, or apart if below 0
    pub trace: D,
}

impl<D: QuantizedDecimalUnwrappedTrait> SynapseLearning<D> {
    pub fn new(weight: D) -> Self {
        Self {
            weight,
            trace: D::QUANT_ZERO,
        }
    }
}

#[derive(Debug, thiserror::Error, Clone, Copy, PartialEq)]
pub enum PlasticityRuleError {
    #[error("A learning rate of {0} is not possible, it must be above 0!")]
    InvalidLearningRate(f32),
    #[error("A maximum weight of {0} is not possible, it must be above 0 and fit the quantization of the weights!")]
    InvalidMaxWeight(f32),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> PlasticityRuleSettings {
        PlasticityRuleSettings {
            window: PlasticityWindow::new(1).unwrap(),
            constant: 1,
            ltp_multiplier: 2,
            ltd_multiplier: 1,
            learning_rate: 1.0,
            trace_decay_bursts: 0,
            max_weight: None,
            one_sided_firing: OneSidedFiring::Weakens,
            is_associative: false,
        }
    }

    #[test]
    fn impossible_settings_are_refused() {
        let error = |settings: PlasticityRuleSettings| settings.check::<f32>().is_err();
        assert!(!error(settings()));
        for learning_rate in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert!(error(PlasticityRuleSettings { learning_rate, ..settings() }), "{learning_rate}");
        }
        for max_weight in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert!(
                error(PlasticityRuleSettings {
                    max_weight: Some(max_weight),
                    ..settings()
                }),
                "{max_weight}"
            );
        }
    }

    #[test]
    fn a_synapse_takes_two_numbers() {
        assert_eq!(size_of::<SynapseLearning<f32>>(), 8);
        assert_eq!(size_of::<SynapseLearning<half::f16>>(), 4);
    }
}
