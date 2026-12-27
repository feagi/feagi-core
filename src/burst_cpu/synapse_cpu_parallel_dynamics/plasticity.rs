//! How synapses learn here: both ends fired in the plasticity window raises the trace, one lowers it (unless ignored), and a signal such as
//! reward turns the fading trace into weight. Call `start_burst` per axon bundle and burst, then `learn_synapse`; nothing allocates.

use crate::burst_cpu::modulator_dynamics::MappingModulation;
use crate::burst_cpu::spike_train::fired_within;
use crate::burst_cpu::synapse_cpu_parallel_dynamics::{SynapseCPUBundleState, SynapseCPUParallelDynamics};
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::spike_train::SpikeTrain;
use crate::connectome_basis::synapse_models::plasticity::{OneSidedFiring, PlasticityRuleSettings, PlasticityWindow, SynapseLearning};
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::SMV2VPlasticDefinition;
use crate::basis::prelude::{QuantizedDecimalUnwrappedTrait, QuantizedElementBase};

/// What the synapses of an axon bundle do in a burst
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BurstLearning {
    /// Nothing, not even their traces change
    #[default]
    Rests,
    /// Their traces change, their weights don't
    TracesOnly,
    Reward,
    Punishment,
}

/// What this engine works out from the settings of a plastic axon bundle for the burst it runs, anew in every burst
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlasticBundleState<Weight> {
    pub learning: BurstLearning,
    /// What is left of a trace after this burst
    pub trace_decay: Weight,
    /// Learning rate and signal together
    pub scale: Weight,
    pub step_up: Weight,
    pub step_down: Weight,
    /// What the trace goes down by if only one end fired: 1 or 0
    pub apart: Weight,
    /// Raising a weight stops here. Infinity for no limit
    pub max_weight: Weight,
    /// Times what a synapse passes on: -1 for inhibitory synapses, else 1
    pub sign: Weight,
}

impl<Weight: QuantizedDecimalUnwrappedTrait> Default for PlasticBundleState<Weight> {
    fn default() -> Self {
        let zero = Weight::QUANT_ZERO;
        Self {
            learning: BurstLearning::Rests,
            trace_decay: zero,
            scale: zero,
            step_up: zero,
            step_down: zero,
            apart: zero,
            max_weight: zero,
            sign: zero,
        }
    }
}

/// What decides if and how strongly an axon bundle learns in a burst, apart from its own data
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AxonBundleLearningInputs {
    /// From what fired in the burst before
    pub modulation: MappingModulation,
    /// For how many bursts it is known which neurons fired, the current one included
    pub bursts_recorded: u32,
}

/// What a synapse model that learns does besides sending. A model without it can't be asked to learn
pub trait LearningSynapseCPUParallelDynamics<FIQ, SM>: SynapseCPUParallelDynamics<FIQ, SM>
where
    FIQ: FeagiIndexQuantization,
    SM: SynapseCPUBundleState,
{
    /// Called per axon bundle and burst, after `process_model_axon_bundle_dynamics`
    fn prepare_model_learning(
        learning: &AxonBundleLearningInputs,
        axon_bundle_properties: &SM::AxonBundleDataProperties,
        axon_bundle_internal: &SM::AxonBundleDataInternal,
        axon_bundle_scratch: &mut SM::AxonBundleDataScratch,
        bundle_state: &mut SM::BundleState,
    );

    /// What the synapses of a prepared axon bundle do in this burst, and if their weights change only while both ends fired
    fn burst_learning(
        axon_bundle_properties: &SM::AxonBundleDataProperties,
        axon_bundle_scratch: &SM::AxonBundleDataScratch,
        bundle_state: &SM::BundleState,
    ) -> (BurstLearning, bool);

    /// Called per synapse of an axon bundle that doesn't rest in this burst, no matter if its source neuron fired. Runs after
    /// the synapse passed on what it got, so changes show from the next burst on
    fn process_model_synapse_learning<P: PairRule, S: BurstSignal>(
        source: SpikeTrain<'_>,
        destination: SpikeTrain<'_>,
        axon_bundle_properties: &SM::AxonBundleDataProperties,
        axon_bundle_scratch: &SM::AxonBundleDataScratch,
        bundle_state: &SM::BundleState,
        synapse_internal: &mut SM::SynapseDataInternal,
    );
}

//region Choices settled by type

/// Which ends have to fire for the weight of a synapse to change
pub trait PairRule {
    const NEEDS_BOTH: bool;
}

/// Any synapse with a trace changes
pub struct PlainPairs;

/// For the connections memory areas learn: only a synapse whose two ends fired changes
pub struct AssociativePairs;

impl PairRule for PlainPairs {
    const NEEDS_BOTH: bool = false;
}

impl PairRule for AssociativePairs {
    const NEEDS_BOTH: bool = true;
}

/// What the signal of a burst does to weights
pub trait BurstSignal {
    const CHANGES_WEIGHTS: bool;

    /// What is added to a weight whose synapse has this trace, which isn't 0
    fn change<SM: SMV2VPlasticDefinition>(state: &PlasticBundleState<SM::Weight>, trace: SM::Weight) -> SM::Weight;
}

/// No signal. Not the same as a change of 0, which brings down a weight that is above the limit
pub struct TracesOnly;

pub struct Rewarded;

pub struct Punished;

impl BurstSignal for TracesOnly {
    const CHANGES_WEIGHTS: bool = false;

    #[inline]
    fn change<SM: SMV2VPlasticDefinition>(_state: &PlasticBundleState<SM::Weight>, _trace: SM::Weight) -> SM::Weight {
        SM::Weight::QUANT_ZERO
    }
}

impl BurstSignal for Rewarded {
    const CHANGES_WEIGHTS: bool = true;

    #[inline]
    fn change<SM: SMV2VPlasticDefinition>(state: &PlasticBundleState<SM::Weight>, trace: SM::Weight) -> SM::Weight {
        if trace > SM::Weight::QUANT_ZERO {
            state.scale * trace * state.step_up
        } else {
            state.scale * trace * state.step_down
        }
    }
}

impl BurstSignal for Punished {
    const CHANGES_WEIGHTS: bool = true;

    #[inline]
    fn change<SM: SMV2VPlasticDefinition>(state: &PlasticBundleState<SM::Weight>, trace: SM::Weight) -> SM::Weight {
        if trace > SM::Weight::QUANT_ZERO {
            state.scale * trace * state.step_down
        } else {
            // Both are below 0, so this would raise the weight. Punishment never does
            SM::Weight::QUANT_ZERO
        }
    }
}

//endregion

//region Once per axon bundle

/// The size of a step from the constant of a connection and its multiplier, as genomes hold them
pub fn step_size(constant: i64, multiplier: i8) -> u8 {
    let size = constant.saturating_mul(i64::from(multiplier));
    // Cannot fail once clamped
    size.clamp(0, i64::from(u8::MAX)) as u8
}

/// The weight a synapse starts with that is made because its ends fired together
pub fn weight_of_new_synapse<D: QuantizedDecimalUnwrappedTrait>(rule: &PlasticityRuleSettings) -> D {
    D::from_quantized_unsigned_integer(step_size(rule.constant, rule.ltp_multiplier))
}

/// If a history of this many bursts, the current one included, is as long as the window. Nothing is
/// learned before that
#[inline]
pub fn is_covered_by(window: PlasticityWindow, bursts_recorded: u32) -> bool {
    bursts_recorded >= u32::from(window.bursts())
}

/// This burst's numbers from checked settings; `signal` scales every change (1 unrewarded, below 0 punishment, 0 traces only).
/// None if the synapses must not learn, or signal and both steps are 0.
pub fn start_burst<Weight: QuantizedDecimalUnwrappedTrait>(
    state: &mut PlasticBundleState<Weight>,
    rule: &PlasticityRuleSettings,
    signal: Option<f32>,
) {
    let trace_decay = match rule.trace_decay_bursts {
        0 => 0.0,
        // Not from the standard library, as that takes it from the platform. The last digit differs between
        // some, so the same brain would learn slightly differently on each
        bursts => libm::expf(-1.0 / bursts as f32),
    };
    let step_down = Weight::from_quantized_unsigned_integer(step_size(rule.constant, rule.ltd_multiplier));
    let weakens_apart =
        rule.one_sided_firing == OneSidedFiring::Weakens && step_down > Weight::QUANT_ZERO && !rule.is_associative;
    state.trace_decay = Weight::from_quantization(trace_decay);
    state.step_up = weight_of_new_synapse(rule);
    state.step_down = step_down;
    state.apart = if weakens_apart { Weight::QUANT_ONE } else { Weight::QUANT_ZERO };
    state.max_weight = Weight::from_quantization(rule.max_weight.unwrap_or(f32::INFINITY));

    let has_steps = state.step_up != Weight::QUANT_ZERO || state.step_down != Weight::QUANT_ZERO;
    state.learning = match signal {
        None => BurstLearning::Rests,
        Some(signal) if !has_steps && signal == 0.0 => BurstLearning::Rests,
        Some(signal) if signal > 0.0 => BurstLearning::Reward,
        Some(signal) if signal < 0.0 => BurstLearning::Punishment,
        Some(_) => BurstLearning::TracesOnly,
    };
    // Multiplied before the conversion, as the other order rounds differently
    state.scale = Weight::from_quantization(rule.learning_rate * signal.unwrap_or(0.0));
}

//endregion

//region Per synapse

/// Which ends of a synapse fired within the plasticity window
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FiredInWindow {
    Neither,
    /// The source or the destination neuron. Learning does not set them apart
    OnlyOne,
    Both,
}

impl FiredInWindow {
    #[inline]
    pub fn new(source: bool, destination: bool) -> Self {
        match (source, destination) {
            (false, false) => Self::Neither,
            (true, true) => Self::Both,
            _ => Self::OnlyOne,
        }
    }
}

/// If a neuron fired in the bursts the window holds, the newest one included
#[inline]
pub fn saw_fire(window: PlasticityWindow, train: SpikeTrain<'_>) -> bool {
    fired_within(train, usize::from(window.bursts()))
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

/// One burst of learning for one synapse of a bundle that doesn't rest.
/// The calculation order matches the previous engine; another order rounds differently.
#[inline]
pub fn learn_synapse<SM: SMV2VPlasticDefinition, P: PairRule, S: BurstSignal>(
    state: &PlasticBundleState<SM::Weight>,
    synapse: &mut SynapseLearning<SM::Weight>,
    ends: FiredInWindow,
) -> LearningResult {
    let mut trace = synapse.trace * state.trace_decay;
    match ends {
        FiredInWindow::Both => trace += SM::Weight::QUANT_ONE,
        FiredInWindow::OnlyOne => trace -= state.apart,
        FiredInWindow::Neither => {}
    }
    synapse.trace = trace;

    let is_held_back = P::NEEDS_BOTH && ends != FiredInWindow::Both;
    if !S::CHANGES_WEIGHTS || trace == SM::Weight::QUANT_ZERO || is_held_back {
        return LearningResult::NONE;
    }

    let change = S::change::<SM>(state, trace);
    let before = synapse.weight;
    let mut weight = before + change;
    // Applies to a change of 0 too, which brings down a weight that was set above the limit
    if change >= SM::Weight::QUANT_ZERO {
        if weight > state.max_weight {
            weight = state.max_weight;
        }
    } else if weight < SM::Weight::QUANT_ZERO {
        weight = SM::Weight::QUANT_ZERO;
    }
    synapse.weight = weight;
    LearningResult {
        was_strengthened: change > SM::Weight::QUANT_ZERO,
        is_weight_changed: weight != before,
    }
}

//endregion

#[cfg(test)]
#[path = "plasticity_tests.rs"]
mod tests;
