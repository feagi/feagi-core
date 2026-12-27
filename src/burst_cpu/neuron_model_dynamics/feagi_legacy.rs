// Only the rayon engine calls it
#[cfg_attr(not(feature = "burst-cpu"), allow(dead_code))]
pub(in crate::burst_cpu) mod leak_regulation;

use crate::burst_cpu::neuron_model_dynamics::{add_signals, CPUParallelNeuronDynamics, NeuronCPUAreaState, NeuronCPUParallelDynamics};
use crate::burst_cpu::shared_structs::NeuronRandom;
use crate::burst_cpu::modulator_dynamics::{ModulatorList, ModulatorSignal};
use crate::burst_basis::neuron_io::NeuronSignal;
use crate::connectome_basis::modulation::ModulatorKind;
use crate::connectome_basis::neuron_layout::NeuronLayoutOf;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::spike_train::SpikeTrain;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantKind;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::{LeakNeuronState, LeakTarget};
use self::leak_regulation::{
    leak_by_share, leak_charge, leak_homeostat, step_area_leak, step_leak_homeostat, take_in_burst, AreaLeakStep, KeptLeakState, LeakHomeostat,
    LeakHomeostatBurst, LeakTerms,
};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::{NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyTrait};
use crate::basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
use crate::basis::prelude::{QuantizedDecimalTrait, QuantizedDecimalUnwrappedTrait, QuantizedElementBase, QuantizedUnsignedIntegerTrait};
use crate::basis::BurstDelta;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;

/// What the CPU engine keeps of an area of the legacy model. All of it is written again in every burst, `kept` from what it was
#[derive(Debug, Clone, PartialEq)]
pub struct FeagiLegacyAreaState<NM: NMFeagiLegacyTrait> {
    /// What the threshold of each neuron, its offset included, is multiplied with
    pub threshold_factor: NM::MembranePotentialQuant,
    /// The lowest that product counts as: 0 if a modulator of the threshold is listed, else minus infinity
    pub threshold_floor: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
    /// The chance (0 to 1) of a neuron at its threshold to fire
    pub excitability: NM::MembranePotentialQuant,
    /// Bursts from one fire of a run to the next, where the fire limit does something
    pub fire_spacing: Option<Period<NM::Period>>,
    /// The leak of the area where it is more than a fixed share, taken by each neuron that did not fire
    pub leak: Option<LeakTerms<NM::MembranePotentialQuant>>,
    /// None where the leak of the area does not tune itself
    pub homeostat: Option<LeakHomeostat<NM>>,
    /// What this burst means to the homeostat
    pub homeostat_burst: LeakHomeostatBurst,
    /// What the burst before meant to it, which each neuron takes in first. None: the homeostat starts over
    pub leak_take_in: Option<LeakHomeostatBurst>,
    /// Each neuron restarts its leak from the base after taking in
    pub leak_restarts: bool,
    /// What the homeostat carries from burst to burst
    pub kept: KeptLeakState<NM>,
}

impl<NM: NMFeagiLegacyTrait> Default for FeagiLegacyAreaState<NM> {
    fn default() -> Self {
        let one = CorticalAreaNeuronPotential::<NM::MembranePotentialQuant>::QUANT_ONE.deref();
        Self {
            threshold_factor: one,
            threshold_floor: CorticalAreaNeuronPotential::new(QuantizedDecimalTrait::from_quantization(f32::NEG_INFINITY)),
            excitability: one,
            fire_spacing: None,
            leak: None,
            homeostat: None,
            homeostat_burst: LeakHomeostatBurst::default(),
            leak_take_in: None,
            leak_restarts: false,
            kept: KeptLeakState::default(),
        }
    }
}

impl NeuronCPUAreaState for NMFeagiLegacyQuantStandard32Bit {
    type AreaState = FeagiLegacyAreaState<Self>;
}

impl<FIQ: FeagiIndexQuantization, NM> NeuronCPUParallelDynamics<FIQ, NM> for CPUParallelNeuronDynamics<FIQ, NMFeagiLegacyQuantKind>
where
    NM: NMFeagiLegacyTrait + NeuronCPUAreaState<AreaState = FeagiLegacyAreaState<NM>>,
{
    fn rest_neuron(neuron_internal: &mut NM::NeuronDataInternal) {
        neuron_internal.refractory_countdown = Period::QUANT_ZERO;
    }

    fn process_model_cortical_area_dynamics(
        layout_context: &NeuronLayoutOf<FIQ, NM>,
        modulators: ModulatorList<'_, FIQ::CorticalAreaIndexCountQuant>,
        cortical_properties: &NM::CorticalDataProperties,
        cortical_internal: &mut NM::CorticalDataInternal,
        cortical_scratch: &mut NM::CorticalDataScratch,
        area_state: &mut NM::AreaState,
    ) -> () {
        // Worked out once for the area in every burst, and read by each of its neurons
        // Settings are checked before they are set, so none are refused here
        let base_leak = cortical_properties.leak_coefficient.deref();
        let homeostat = cortical_properties.homeostat.and_then(|settings| leak_homeostat(&settings, base_leak).ok());
        let step = step_area_leak::<NM>(cortical_properties, homeostat.as_ref(), &mut area_state.kept);
        set_area_terms::<NM>(modulators.signals(), cortical_properties, homeostat, step, area_state);
    }

    fn process_model_neuron_dynamics<'train>(
        processing_buffer: &mut CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
        burst_delta: &BurstDelta,
        layout_context: &NeuronLayoutOf<FIQ, NM>,
        neuron_linear_index: &CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
        cortical_properties: &NM::CorticalDataProperties,
        cortical_internal: &NM::CorticalDataInternal,
        _cortical_scratch: &NM::CorticalDataScratch,
        area_state: &NM::AreaState,
        neuron_internal: &mut NM::NeuronDataInternal,
        neuron_scratch: &mut NM::NeuronDataScratch,
        neuron_variance: &mut NM::NeuronDataVariance,
        spike_train: impl FnOnce() -> SpikeTrain<'train>,
        random: NeuronRandom,
    ) -> bool {
        // Replicates the dynamics of the previous FEAGI engine (`process_single_neuron` in its
        // `neural_dynamics.rs`), which per burst are V = V * (1 - leak) + input, firing if V is at least
        // the threshold. That engine only looked at neurons getting input, while these run every burst
        // with the input already added to the charge kept from the last one. So here the leak of a burst
        // is applied at its end. Bursts without input go through `process_model_neuron_without_input`.
        //
        // An accumulating neuron ignoring an input that is negative overall is done where the inputs are
        // added up (see `is_lowered_by_negative_input`), as that is the only place that has the sum apart
        // from the charge kept.
        // The leak variability is not used, but neither did the previous engine

        // Before anything can end the step, so that a resting neuron takes its bursts in too
        let spike_train = spike_train();
        take_in_burst::<NM>(area_state, &mut neuron_scratch.leak_state, spike_train);

        // Fired recently, so all input is lost. There is no charge to keep, as firing left it at 0
        if rest_for_a_burst::<NM>(neuron_internal) {
            *processing_buffer = CorticalAreaNeuronPotential::QUANT_ZERO;
            return false;
        }

        let charge = *processing_buffer;
        let own_threshold = cortical_properties.firing_threshold + neuron_variance.firing_threshold_offset;
        let firing_threshold = scale_threshold::<NM>(own_threshold, area_state);
        let firing_threshold_limit = cortical_properties.firing_threshold_limit;
        let is_within_firing_window =
            charge >= firing_threshold && (firing_threshold_limit == CorticalAreaNeuronPotential::QUANT_ZERO || charge <= firing_threshold_limit);

        if is_within_firing_window {
            // The fires in a row come from the spike train, which ends with the burst before. Fires forced by
            // stimulation or replay are in it, so they count too
            let fire_limit = area_state.fire_spacing.map(|spacing| FireLimit { spacing, most_fires: cortical_properties.consecutive_fire_count_max });
            let fires_in_a_row = fire_limit.map_or(NM::FireCount::QUANT_ZERO, |limit| crate::burst_cpu::spike_train::fires_in_a_row(spike_train, limit.spacing, limit.most_fires));
            if fire_limit.is_some_and(|limit| fires_in_a_row >= limit.most_fires) {
                // Checked before the chance, so a neuron that has to pause asks for nothing. The pause is
                // this one burst, after which the train has a gap and the count starts again
            } else if is_excited(area_state.excitability.quant_to_f32(), random) {
                // The charge is left as the outgoing potential, and is cleared once the synapses read it
                neuron_internal.refractory_countdown = cortical_properties.refractory_period;
                if fire_limit.is_some_and(|limit| fires_in_a_row + NM::FireCount::QUANT_ONE >= limit.most_fires) {
                    neuron_internal.refractory_countdown += cortical_properties.snooze_period;
                }
                return true;
            }
        }

        // Not firing, with a burst in which it did not rest either. It leaves no fire in the train, so a run of
        // fires is over
        keep_or_clear_charge::<NM>(processing_buffer, cortical_properties, area_state, &neuron_scratch.leak_state);
        false
    }

    const FIRES_ONLY_WITH_INPUT: bool = true;

    fn process_model_neuron_without_input<'train>(
        processing_buffer: &mut CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
        cortical_properties: &NM::CorticalDataProperties,
        _cortical_scratch: &NM::CorticalDataScratch,
        area_state: &NM::AreaState,
        neuron_internal: &mut NM::NeuronDataInternal,
        neuron_scratch: &mut NM::NeuronDataScratch,
        spike_train: impl FnOnce() -> SpikeTrain<'train>,
    ) {
        take_in_burst::<NM>(area_state, &mut neuron_scratch.leak_state, spike_train());
        // A resting neuron only counts down. One that is not resting has a quiet burst, which leaves a gap in
        // its train and so ends a run
        if !rest_for_a_burst::<NM>(neuron_internal) {
            keep_or_clear_charge::<NM>(processing_buffer, cortical_properties, area_state, &neuron_scratch.leak_state);
        }
    }

    fn is_lowered_by_negative_input(cortical_properties: &NM::CorticalDataProperties) -> bool {
        // The previous engine let an accumulating neuron ignore an input that is negative overall
        !cortical_properties.is_accumulating_charge
    }

    /// Neurons that keep their charge leave out what the signals of a call add up to if it is below 0. Without a signal below 0 they are
    /// added one by one, which saves the sums
    fn process_model_outside_signals(
        potentials: &mut [CorticalAreaNeuronPotential<NM::MembranePotentialQuant>],
        signals: &[NeuronSignal<FIQ>],
        cortical_properties: &NM::CorticalDataProperties,
    ) {
        // Looks at every signal, as the compiler can then look at several at once. Not true for one that is not a number either
        let all_zero_or_above = || signals.iter().fold(true, |all, signal| all & (signal.potential >= 0.0));
        if !cortical_properties.is_accumulating_charge || all_zero_or_above() {
            return add_signals(potentials, signals);
        }
        let mut sums = vec![0.0; potentials.len()];
        for signal in signals {
            sums[signal.neuron.quant_to_usize()] += signal.potential;
        }
        // The first signal of a neuron takes its sum and leaves 0, so it is judged once
        for signal in signals {
            let neuron = signal.neuron.quant_to_usize();
            let sum = core::mem::take(&mut sums[neuron]);
            if sum > 0.0 {
                potentials[neuron] += CorticalAreaNeuronPotential::new(NM::MembranePotentialQuant::from_quantization(sum));
            }
        }
    }
}

/// The threshold of a neuron, with its offset, as the modulators of its area make it
#[inline(always)]
fn scale_threshold<NM: NMFeagiLegacyTrait>(
    own_threshold: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
    state: &FeagiLegacyAreaState<NM>,
) -> CorticalAreaNeuronPotential<NM::MembranePotentialQuant> {
    let scaled = CorticalAreaNeuronPotential::new(own_threshold.deref() * state.threshold_factor);
    // The floor also stands for a product that is not a number (infinity times 0)
    if scaled >= state.threshold_floor { scaled } else { state.threshold_floor }
}

/// What the neurons of an area read to decide whether to fire and what they keep. As in the previous engine, a value with a modulator
/// listed is kept within its limits, also while its factor is 1
fn set_area_terms<NM: NMFeagiLegacyTrait>(
    signals: impl Iterator<Item = ModulatorSignal>,
    properties: &NM::CorticalDataProperties,
    homeostat: Option<LeakHomeostat<NM>>,
    step: AreaLeakStep,
    state: &mut FeagiLegacyAreaState<NM>,
) {
    // None: no modulator of this is listed. Multiplied in the order of the list, as that decides the last digit
    let (mut threshold, mut chance, mut leak, mut constant) = (None::<f32>, None::<f32>, None::<f32>, None::<f32>);
    for ModulatorSignal { kind, signal } in signals {
        let factor = match kind {
            ModulatorKind::FiringThreshold => &mut threshold,
            ModulatorKind::FiringProbability => &mut chance,
            ModulatorKind::Leak => &mut leak,
            ModulatorKind::ConstantLeak => &mut constant,
            _ => continue,
        };
        *factor.get_or_insert(1.0) *= 1.0 + signal;
    }
    let number = NM::MembranePotentialQuant::from_quantization::<f32>;
    // Without a modulator of the threshold a negative one stays as it is
    let lowest = if threshold.is_some() { 0.0 } else { f32::NEG_INFINITY };
    let own_chance = properties.excitability.quant_to_f32();
    let excitability = chance.map_or(own_chance, |factor| (own_chance * factor).clamp(0.0, 1.0));
    let own_constant = properties.constant_leak.quant_to_f32();
    let own_share = properties.leak_coefficient.quant_to_f32();
    // Any of these makes the leak more than the fixed share that `keep_or_clear_charge` takes by itself. So does a share that
    // is not finite, which would leave a charge that is no number
    let is_more_than_a_share = own_constant != 0.0 || !own_share.is_finite() || homeostat.is_some() || leak.is_some() || constant.is_some();
    let leak = is_more_than_a_share.then(|| {
        let share_factor = leak.unwrap_or(1.0);
        let share = own_share * share_factor;
        LeakTerms {
            // `clamp` keeps what is not a number
            share: number(if share.is_nan() { 0.0 } else { share.clamp(0.0, 1.0) }),
            share_factor: number(share_factor),
            constant_leak: number((own_constant * constant.unwrap_or(1.0)).max(0.0)),
        }
    });
    // Every field is named, as the state stays between bursts. What lasts is carried over
    *state = FeagiLegacyAreaState {
        threshold_factor: number(threshold.unwrap_or(1.0)),
        threshold_floor: CorticalAreaNeuronPotential::new(number(lowest)),
        excitability: number(excitability),
        fire_spacing: fire_spacing::<NM>(properties),
        leak,
        homeostat,
        homeostat_burst: step.burst,
        leak_take_in: step.take_in,
        leak_restarts: step.restarts,
        kept: state.kept,
    };
}

/// Counts a rest down by a burst, if the neuron is resting. Gives true if it was
fn rest_for_a_burst<NM: NMFeagiLegacyTrait>(neuron_internal: &mut NM::NeuronDataInternal) -> bool {
    if neuron_internal.refractory_countdown <= Period::QUANT_ZERO {
        return false;
    }
    neuron_internal.refractory_countdown -= Period::QUANT_ONE;
    true
}

/// How many bursts back a neuron of the legacy model looks at its own fires: as many as its fire limit needs, and the
/// burst before for a homeostat. 0 where there is neither
pub fn spike_train_bursts<NM: NMFeagiLegacyTrait>(cortical_properties: &NMFeagiLegacyDataCorticalProperties<NM>) -> usize {
    let most_fires = cortical_properties.consecutive_fire_count_max.quant_to_usize();
    let of_fire_limit = fire_spacing::<NM>(cortical_properties).map_or(0, |spacing| (spacing.quant_to_f32() as usize).saturating_mul(most_fires));
    of_fire_limit.max(usize::from(cortical_properties.homeostat.is_some()))
}

/// An area's fire limit as read from a spike train: at most `most_fires` fires in a row, `spacing` bursts apart
#[derive(Clone, Copy)]
struct FireLimit<P, C> {
    spacing: P,
    most_fires: C,
}

/// The spacing of an area's fire limit; runs have fires one rest and one burst apart.
/// None where the limit does nothing (no limit, or rest of a burst or more with no pause); those neurons need no spike train.
fn fire_spacing<NM: NMFeagiLegacyTrait>(properties: &NM::CorticalDataProperties) -> Option<Period<NM::Period>> {
    if properties.consecutive_fire_count_max.is_zero() {
        return None;
    }
    let rest = properties.refractory_period;
    let rest_bursts = bursts_resting(rest);
    let pause_bursts = bursts_resting(rest + properties.snooze_period).saturating_sub(rest_bursts);
    if rest_bursts > 0 && pause_bursts == 0 {
        return None;
    }
    Some(Period::new(QuantizedDecimalTrait::from_quantization(rest_bursts.saturating_add(1) as f32)))
}

/// How many bursts a countdown that starts at `period` rests for: it counts down by one in each until it is 0 or less
fn bursts_resting<P: QuantizedDecimalTrait>(period: P) -> usize {
    let period = period.quant_to_f32();
    if period > 0.0 {
        period.ceil() as usize
    } else {
        0
    }
}

/// What a neuron that did not fire has left of its charge: the leaked rest if it accumulates, else nothing
fn keep_or_clear_charge<NM: NMFeagiLegacyTrait>(
    processing_buffer: &mut CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
    cortical_properties: &NM::CorticalDataProperties,
    area_state: &FeagiLegacyAreaState<NM>,
    leak_state: &LeakNeuronState<NM>,
) {
    if !cortical_properties.is_accumulating_charge {
        *processing_buffer = CorticalAreaNeuronPotential::QUANT_ZERO;
    } else if let Some(terms) = &area_state.leak {
        let charge = leaked::<NM>(processing_buffer.quant_to_f32(), terms, area_state, leak_state);
        *processing_buffer = CorticalAreaNeuronPotential::new(NM::MembranePotentialQuant::from_quantization(charge));
    } else {
        leak_by_share(processing_buffer, CorticalAreaNeuronPotential::QUANT_ONE, cortical_properties.leak_coefficient);
    }
}

/// The charge after a leak that is more than a fixed share. A homeostat gives the leak of a neuron that did not fire in this burst. Its
/// state is only read here, and takes the burst in at the start of the next one
fn leaked<NM: NMFeagiLegacyTrait>(
    charge: f32,
    terms: &LeakTerms<NM::MembranePotentialQuant>,
    area_state: &FeagiLegacyAreaState<NM>,
    leak_state: &LeakNeuronState<NM>,
) -> f32 {
    let (mut share, mut current) = (terms.share.quant_to_f32(), 0.0);
    if let Some(homeostat) = &area_state.homeostat {
        let driven = step_leak_homeostat(homeostat, &area_state.homeostat_burst, &mut { *leak_state }, false);
        // Modulators act on a driven share, never on a driven current
        match homeostat.target {
            LeakTarget::Coefficient => share = (driven * terms.share_factor.quant_to_f32()).clamp(0.0, 1.0),
            LeakTarget::Current => current = driven,
        }
    }
    leak_charge(charge, share, terms.constant_leak.quant_to_f32() + current, 1)
}

/// If a neuron able to fire does, which it has a chance of `excitability` (0 to 1) to
fn is_excited(excitability: f32, random: NeuronRandom) -> bool {
    // The same cut offs as the previous engine, and only asking in between
    excitability >= 0.999 || (excitability > 0.0 && random.get().happens(excitability))
}

//region Tests

#[cfg(test)]
mod tests {
    use super::*;

    type NM = NMFeagiLegacyQuantStandard32Bit;

    /// Threshold factor, threshold floor and chance, as bits, of an area with this excitability and these modulator signals
    fn terms(excitability: f32, signals: &[(ModulatorKind, f32)]) -> [u32; 3] {
        let properties = plain_properties(excitability);
        let mut state = FeagiLegacyAreaState::<NM>::default();
        let signals = signals.iter().map(|&(kind, signal)| ModulatorSignal { kind, signal });
        set_area_terms::<NM>(signals, &properties, None, Default::default(), &mut state);
        [state.threshold_factor, state.threshold_floor.deref(), state.excitability].map(f32::to_bits)
    }

    /// An area with no leak at all
    fn plain_properties(excitability: f32) -> NMFeagiLegacyDataCorticalProperties<NM> {
        let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
        NMFeagiLegacyDataCorticalProperties::<NM> {
            refractory_period: Period::QUANT_ZERO,
            firing_threshold: CorticalAreaNeuronPotential::new(1.0),
            leak_coefficient: zero,
            leak_variability: zero,
            postsynaptic_current: zero,
            postsynaptic_current_max: zero,
            degeneration: zero,
            firing_threshold_limit: zero,
            excitability: CorticalAreaNeuronPotential::new(excitability),
            consecutive_fire_count_max: 0,
            snooze_period: Period::QUANT_ZERO,
            is_accumulating_charge: false,
            constant_leak: CorticalAreaNeuronPotential::QUANT_ZERO,
            homeostat: None,
        }
    }

    fn bits(terms: [f32; 3]) -> [u32; 3] {
        terms.map(f32::to_bits)
    }

    #[test]
    fn without_a_modulator_of_them_an_area_keeps_its_own_threshold_and_chance() {
        let own = bits([1.0, f32::NEG_INFINITY, 0.25]);
        assert_eq!(terms(0.25, &[]), own);
        assert_eq!(terms(0.25, &[(ModulatorKind::Leak, 4.0), (ModulatorKind::ConstantLeak, -1.0)]), own);
    }

    #[test]
    fn several_modulators_of_a_kind_multiply_in_the_order_of_the_list() {
        use ModulatorKind::{FiringProbability as Chance, FiringThreshold as Threshold, Leak};
        let product = |signals: [f32; 3]| signals.iter().fold(1.0f32, |product, signal| product * (1.0 + signal));
        let signals = [0.1f32, 0.2, 0.3];
        let backwards = [0.3f32, 0.2, 0.1];
        assert_ne!(product(signals).to_bits(), product(backwards).to_bits(), "an example in which the order shows");
        for (threshold, chance) in [(signals, backwards), (backwards, signals)] {
            let mixed = [
                (Threshold, threshold[0]),
                (Leak, 4.0),
                (Chance, chance[0]),
                (Threshold, threshold[1]),
                (Chance, chance[1]),
                (Chance, chance[2]),
                (Threshold, threshold[2]),
            ];
            assert_eq!(terms(0.25, &mixed), bits([product(threshold), 0.0, 0.25 * product(chance)]));
        }
    }

    #[test]
    fn a_threshold_that_is_not_a_number_counts_as_the_floor() {
        let mut state = FeagiLegacyAreaState::<NM> { threshold_factor: 0.0, ..Default::default() };
        let infinite = CorticalAreaNeuronPotential::new(f32::INFINITY);
        for floor in [0.0, f32::NEG_INFINITY] {
            state.threshold_floor = CorticalAreaNeuronPotential::new(floor);
            assert_eq!(scale_threshold::<NM>(infinite, &state).deref().to_bits(), floor.to_bits());
        }
    }

    /// Also while its signal is silent or has ended, a listed modulator of the threshold puts the floor at 0
    #[test]
    fn a_listed_modulator_counts_while_it_is_silent() {
        assert_eq!(terms(0.25, &[(ModulatorKind::FiringThreshold, 0.0)]), bits([1.0, 0.0, 0.25]));
        assert_eq!(terms(0.25, &[(ModulatorKind::FiringProbability, 0.0)]), bits([1.0, f32::NEG_INFINITY, 0.25]));
        assert_eq!(terms(0.75, &[(ModulatorKind::FiringProbability, 1.0)]), bits([1.0, f32::NEG_INFINITY, 1.0]));
        assert_eq!(terms(0.75, &[(ModulatorKind::FiringProbability, -2.0)]), bits([1.0, f32::NEG_INFINITY, 0.0]));
    }
    /// Share, its factor and constant leak of an area with a leak share of 0.1 and this constant leak, under these signals
    fn leak_terms(constant_leak: f32, signals: &[(ModulatorKind, f32)]) -> Option<[f32; 3]> {
        let mut properties = plain_properties(1.0);
        properties.leak_coefficient = CorticalAreaNeuronPotential::new(0.1);
        properties.constant_leak = CorticalAreaNeuronPotential::new(constant_leak);
        let mut state = FeagiLegacyAreaState::<NM>::default();
        let signals = signals.iter().map(|&(kind, signal)| ModulatorSignal { kind, signal });
        set_area_terms::<NM>(signals, &properties, None, Default::default(), &mut state);
        state.leak.map(|terms| [terms.share, terms.share_factor, terms.constant_leak])
    }

    #[test]
    fn leak_factors_come_from_the_leak_kinds_alone_and_stay_within_limits() {
        use ModulatorKind::{ConstantLeak, FiringThreshold, Leak};
        assert_eq!(leak_terms(0.0, &[(FiringThreshold, 1.0)]), None, "a fixed share alone");
        assert_eq!(leak_terms(2.0, &[]), Some([0.1, 1.0, 2.0]));
        // Two of a kind multiply: 1.5 * 2.0 = 3.0. Added they would be 2.5
        let two = [(Leak, 0.5), (FiringThreshold, 1.0), (Leak, 1.0), (ConstantLeak, 0.5), (ConstantLeak, 1.0)];
        assert_eq!(leak_terms(2.0, &two), Some([0.1 * 3.0, 3.0, 6.0]));
        assert_eq!(leak_terms(2.0, &[(Leak, 40.0), (ConstantLeak, -2.0)]), Some([1.0, 41.0, 0.0]));
    }
}

//endregion
