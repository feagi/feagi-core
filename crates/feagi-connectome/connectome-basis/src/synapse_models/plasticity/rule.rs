use crate::synapse_models::plasticity::window::{FiredInWindow, PlasticityWindow};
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
/// Genome files store the fields by position, so a change of the fields changes the genome file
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

/// The size of a step from the constant of a connection and its multiplier, as genomes hold them
pub fn step_size(constant: i64, multiplier: i8) -> u8 {
    let size = constant.saturating_mul(i64::from(multiplier));
    // Cannot fail once clamped
    size.clamp(0, i64::from(u8::MAX)) as u8
}

/// [`PlasticityRuleSettings`], with everything worked out that is the same for every burst
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct PlasticityRule<D: QuantizedDecimalUnwrappedTrait> {
    window: PlasticityWindow,
    learning_rate: f32,
    step_up: D,
    step_down: D,
    trace_decay: D,
    max_weight: Option<D>,
    does_one_sided_firing_weaken: bool,
    is_associative: bool,
}

impl<D: QuantizedDecimalUnwrappedTrait> PlasticityRule<D> {
    pub fn new(settings: &PlasticityRuleSettings) -> Result<Self, PlasticityRuleError> {
        if !(settings.learning_rate.is_finite() && settings.learning_rate > 0.0) {
            return Err(PlasticityRuleError::InvalidLearningRate(settings.learning_rate));
        }
        let max_weight = match settings.max_weight {
            Some(limit) if limit > 0.0 => Some(D::try_from_quantization(limit).map_err(|_| PlasticityRuleError::InvalidMaxWeight(limit))?),
            Some(limit) => return Err(PlasticityRuleError::InvalidMaxWeight(limit)),
            None => None,
        };
        let trace_decay = match settings.trace_decay_bursts {
            0 => 0.0,
            // Not from the standard library, as that takes it from the platform. The last digit differs between
            // some, so the same brain would learn slightly differently on each
            bursts => libm::expf(-1.0 / bursts as f32),
        };
        let step_up = step_size(settings.constant, settings.ltp_multiplier);
        let step_down = D::from_quantized_unsigned_integer(step_size(settings.constant, settings.ltd_multiplier));
        Ok(Self {
            window: settings.window,
            learning_rate: settings.learning_rate,
            step_up: D::from_quantized_unsigned_integer(step_up),
            step_down,
            trace_decay: D::from_quantization(trace_decay),
            max_weight,
            does_one_sided_firing_weaken: settings.one_sided_firing == OneSidedFiring::Weakens
                && step_down > D::QUANT_ZERO
                && !settings.is_associative,
            is_associative: settings.is_associative,
        })
    }

    pub fn window(&self) -> PlasticityWindow {
        self.window
    }

    /// The weight a synapse starts with that is made because its ends fired together
    pub fn weight_of_new_synapse(&self) -> D {
        self.step_up
    }

    /// What learning does in one burst. `signal` scales every change: 1 for learning without reward, below
    /// 0 for punishment. At 0 only the traces change.
    ///
    /// None if the signal and both steps are 0. Then nothing changes, not even the traces. The same goes
    /// for a burst in which learning is stopped, so don't call this then
    pub fn this_burst(&self, signal: f32) -> Option<PlasticityStep<D>> {
        let has_steps = self.step_up != D::QUANT_ZERO || self.step_down != D::QUANT_ZERO;
        if !has_steps && signal == 0.0 {
            return None;
        }
        Some(PlasticityStep {
            trace_decay: self.trace_decay,
            scale: D::from_quantization(self.learning_rate * signal),
            signal: match signal {
                signal if signal > 0.0 => SignalDirection::Reward,
                signal if signal < 0.0 => SignalDirection::Punishment,
                _ => SignalDirection::None,
            },
            step_up: self.step_up,
            step_down: self.step_down,
            max_weight: self.max_weight,
            does_one_sided_firing_weaken: self.does_one_sided_firing_weaken,
            is_associative: self.is_associative,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum SignalDirection {
    None,
    Reward,
    Punishment,
}

/// What learning does in one burst, the same for every synapse of an axon bundle
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct PlasticityStep<D: QuantizedDecimalUnwrappedTrait> {
    trace_decay: D,
    /// Learning rate and signal together
    scale: D,
    /// Kept apart from `scale`, which may have become 0 by rounding
    signal: SignalDirection,
    step_up: D,
    step_down: D,
    max_weight: Option<D>,
    does_one_sided_firing_weaken: bool,
    is_associative: bool,
}

impl<D: QuantizedDecimalUnwrappedTrait> PlasticityStep<D> {
    /// One burst of learning for one synapse. Reads and writes nothing else.
    ///
    /// The order of the calculations is that of the previous engine, as another order rounds differently
    #[inline]
    pub fn learn(&self, synapse: &mut SynapseLearning<D>, ends: FiredInWindow) -> LearningResult {
        let mut trace = synapse.trace * self.trace_decay;
        match ends {
            FiredInWindow::Both => trace += D::QUANT_ONE,
            FiredInWindow::OnlyOne if self.does_one_sided_firing_weaken => trace -= D::QUANT_ONE,
            _ => {}
        }
        synapse.trace = trace;

        let is_held_back = self.is_associative && ends != FiredInWindow::Both;
        if self.signal == SignalDirection::None || trace == D::QUANT_ZERO || is_held_back {
            return LearningResult::NONE;
        }

        let change = match (self.signal, trace > D::QUANT_ZERO) {
            (SignalDirection::Reward, true) => self.scale * trace * self.step_up,
            // Both are below 0, so this would raise the weight. Punishment never does
            (SignalDirection::Punishment, false) => D::QUANT_ZERO,
            _ => self.scale * trace * self.step_down,
        };
        let before = synapse.weight;
        let mut weight = before + change;
        // Applies to a change of 0 too, which brings down a weight that was set above the limit
        if change >= D::QUANT_ZERO {
            if let Some(max_weight) = self.max_weight {
                if weight > max_weight {
                    weight = max_weight;
                }
            }
        } else if weight < D::QUANT_ZERO {
            weight = D::QUANT_ZERO;
        }
        synapse.weight = weight;
        LearningResult {
            was_strengthened: change > D::QUANT_ZERO,
            is_weight_changed: weight != before,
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

/// What a burst of learning did to a synapse
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LearningResult {
    /// The synapse was to become stronger. Its weight may still be the same, if it was at the limit
    pub was_strengthened: bool,
    pub is_weight_changed: bool,
}

impl LearningResult {
    const NONE: Self = Self {
        was_strengthened: false,
        is_weight_changed: false,
    };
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

    const BOTH: FiredInWindow = FiredInWindow::Both;
    const ONE: FiredInWindow = FiredInWindow::OnlyOne;
    const NEITHER: FiredInWindow = FiredInWindow::Neither;
    const REWARD: f32 = 1.0;
    const PUNISHMENT: f32 = -1.0;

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

    /// Weight and trace after the bursts, each a signal and the ends that fired, starting from a weight of 20
    fn play(settings: &PlasticityRuleSettings, bursts: &[(f32, FiredInWindow)]) -> (f32, f32) {
        let rule = PlasticityRule::<f32>::new(settings).unwrap();
        let mut synapse = SynapseLearning::new(20.0);
        for (signal, ends) in bursts {
            if let Some(step) = rule.this_burst(*signal) {
                step.learn(&mut synapse, *ends);
            }
        }
        (synapse.weight, synapse.trace)
    }

    #[test]
    fn every_pair_of_signal_and_firing_takes_its_own_step() {
        let after = |signal, ends| play(&settings(), &[(signal, ends)]);
        assert_eq!(after(REWARD, BOTH), (22.0, 1.0));
        assert_eq!(after(REWARD, ONE), (19.0, -1.0));
        assert_eq!(after(REWARD, NEITHER), (20.0, 0.0));
        assert_eq!(after(PUNISHMENT, BOTH), (19.0, 1.0));
        // Punishment never raises a weight
        assert_eq!(after(PUNISHMENT, ONE), (20.0, -1.0));
        assert_eq!(after(PUNISHMENT, NEITHER), (20.0, 0.0));
        // Without a signal only the trace changes
        assert_eq!(after(0.0, BOTH), (20.0, 1.0));
        assert_eq!(after(0.0, ONE), (20.0, -1.0));
    }

    #[test]
    fn a_step_of_0_turns_off_its_direction() {
        let no_up = PlasticityRuleSettings { ltp_multiplier: 0, ..settings() };
        assert_eq!(play(&no_up, &[(REWARD, BOTH)]).0, 20.0);
        assert_eq!(play(&no_up, &[(PUNISHMENT, BOTH)]).0, 19.0);

        // Without a step down, firing apart does not lower the trace either
        let no_down = PlasticityRuleSettings { ltd_multiplier: 0, ..settings() };
        assert_eq!(play(&no_down, &[(PUNISHMENT, BOTH)]).0, 20.0);
        assert_eq!(play(&no_down, &[(REWARD, ONE)]), (20.0, 0.0));
    }

    #[test]
    fn nothing_happens_without_steps_and_signal() {
        let no_steps = PlasticityRuleSettings {
            ltp_multiplier: 0,
            ltd_multiplier: 0,
            ..settings()
        };
        let rule = PlasticityRule::<f32>::new(&no_steps).unwrap();
        assert_eq!(rule.this_burst(0.0), None);
        // With a signal the traces still change, and the limit still applies
        assert!(rule.this_burst(REWARD).is_some());
    }

    #[test]
    fn a_late_reward_reaches_a_faded_trace() {
        let fading = PlasticityRuleSettings {
            trace_decay_bursts: 10,
            ..settings()
        };
        let decay = libm::expf(-1.0 / 10.0);
        let mut bursts = vec![(0.0, BOTH)];
        bursts.extend([(0.0, NEITHER); 4]);
        assert_eq!(play(&fading, &bursts).0, 20.0);
        bursts.push((REWARD, NEITHER));
        let trace = (0..5).fold(1.0f32, |trace, _| trace * decay);
        assert_eq!(play(&fading, &bursts), (20.0 + trace * 2.0, trace));

        // Without memory of earlier bursts, the same reward comes too late
        assert_eq!(play(&settings(), &bursts).0, 20.0);
    }

    /// The exact values, rounded to the nearest number of 32 bits
    #[test]
    fn traces_fade_the_same_on_every_platform() {
        for (trace_decay_bursts, bits) in [(1, 0x3ebc_5ab2), (20, 0x3f73_83c6), (60, 0x3f7b_c4c9)] {
            let fading = PlasticityRuleSettings { trace_decay_bursts, ..settings() };
            assert_eq!(play(&fading, &[(0.0, BOTH), (0.0, NEITHER)]).1.to_bits(), bits, "{trace_decay_bursts} bursts");
        }
    }

    #[test]
    fn ignoring_one_sided_firing_keeps_the_credit() {
        let bursts = [(0.0, BOTH), (0.0, ONE), (0.0, ONE), (REWARD, NEITHER)];
        let weakens = PlasticityRuleSettings {
            trace_decay_bursts: 10,
            ..settings()
        };
        let ignores = PlasticityRuleSettings {
            one_sided_firing: OneSidedFiring::IsIgnored,
            ..weakens.clone()
        };
        assert!(play(&weakens, &bursts).0 < 20.0);
        assert!(play(&ignores, &bursts).0 > 20.0);
    }

    #[test]
    fn weights_stay_between_0_and_the_limit() {
        let limited = PlasticityRuleSettings {
            max_weight: Some(21.0),
            ..settings()
        };
        assert_eq!(play(&limited, &[(REWARD, BOTH)]).0, 21.0);
        assert_eq!(play(&limited, &[(PUNISHMENT, BOTH); 30]).0, 0.0);

        // A weight that starts above the limit comes down to it with any change that isn't negative
        let low_limit = PlasticityRuleSettings {
            max_weight: Some(5.0),
            ..settings()
        };
        assert_eq!(play(&low_limit, &[(PUNISHMENT, ONE)]).0, 5.0);
        assert_eq!(play(&low_limit, &[(PUNISHMENT, BOTH)]).0, 19.0);
        assert_eq!(play(&low_limit, &[(0.0, BOTH)]).0, 20.0);
    }

    #[test]
    fn associative_synapses_change_only_while_both_ends_fired() {
        let associative = PlasticityRuleSettings {
            is_associative: true,
            trace_decay_bursts: 10,
            ..settings()
        };
        assert_eq!(play(&associative, &[(REWARD, ONE)]), (20.0, 0.0));
        assert_eq!(play(&associative, &[(0.0, BOTH), (REWARD, NEITHER)]).0, 20.0);
        assert!(play(&associative, &[(0.0, BOTH), (REWARD, BOTH)]).0 > 22.0);
    }

    #[test]
    fn strengthening_is_reported_at_the_limit_too() {
        let limited = PlasticityRuleSettings {
            max_weight: Some(20.0),
            ..settings()
        };
        let rule = PlasticityRule::<f32>::new(&limited).unwrap();
        let mut synapse = SynapseLearning::new(20.0);
        let result = rule.this_burst(REWARD).unwrap().learn(&mut synapse, BOTH);
        assert_eq!(
            result,
            LearningResult {
                was_strengthened: true,
                is_weight_changed: false
            }
        );
        let result = rule.this_burst(PUNISHMENT).unwrap().learn(&mut synapse, BOTH);
        assert_eq!(
            result,
            LearningResult {
                was_strengthened: false,
                is_weight_changed: true
            }
        );
    }

    #[test]
    fn steps_come_from_the_constant_and_its_multiplier() {
        assert_eq!(step_size(5, 2), 10);
        assert_eq!(step_size(100, 127), 255);
        assert_eq!(step_size(1, -3), 0);
        assert_eq!(step_size(-1, -3), 3);
        assert_eq!(step_size(i64::MAX, 2), 255);
        assert_eq!(step_size(i64::MIN, 2), 0);
    }

    #[test]
    fn impossible_settings_are_refused() {
        let error = |settings: PlasticityRuleSettings| PlasticityRule::<f32>::new(&settings).is_err();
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
