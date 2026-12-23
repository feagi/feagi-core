// Only the rayon engine calls it
#[cfg_attr(not(feature = "rayon"), allow(dead_code))]
pub(crate) mod leak_regulation;

use crate::neuron_model_dynamics::{CPUParallelNeuronDynamics, NeuronCPUParallelDynamics};
use crate::shared_structs::NeuronRandom;
use crate::modulator_dynamics::{ModulatorList, ModulatorSignal};
use connectome_basis::modulation::ModulatorKind;
use connectome_basis::neuron_layout::NeuronLayoutOf;
use connectome_basis::neuron_models::model_basis::{NeuronModel};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::spike_train::SpikeTrain;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantKind;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::{LeakNeuronState, LeakRegulationSettings, LeakTarget, LeakTerms};
use self::leak_regulation::{leak_by_share, leak_charge, leak_homeostat, step_area_leak, step_leak_homeostat, take_in_burst};
use connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::{NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyTrait};
use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
use feagi_basis::prelude::{QuantizedDecimalTrait, QuantizedDecimalUnwrappedTrait, QuantizedElementBase, QuantizedUnsignedIntegerTrait};
use feagi_basis::BurstDelta;

impl<FIQ: FeagiIndexQuantization, NM: NeuronModel> NeuronCPUParallelDynamics<FIQ, NM>
for CPUParallelNeuronDynamics<FIQ, NMFeagiLegacyQuantKind> where NM: NMFeagiLegacyTrait {
    fn process_model_cortical_area_dynamics(
        layout_context: &NeuronLayoutOf<FIQ, NM>,
        modulators: ModulatorList<'_, FIQ::CorticalAreaIndexCountQuant>,
        cortical_properties: &NM::CorticalDataProperties,
        cortical_internal: &mut NM::CorticalDataInternal,
        cortical_scratch: &mut NM::CorticalDataScratch,
    ) -> () {
        // Worked out once for the area in every burst, and read by each of its neurons
        cortical_scratch.fire_spacing = fire_spacing::<NM>(cortical_properties);
        // Settings are checked before they are set, so none are refused here
        let base_leak = cortical_properties.leak_coefficient.deref();
        cortical_scratch.homeostat = cortical_properties.homeostat.and_then(|settings| leak_homeostat(&settings, base_leak).ok());
        set_area_terms::<NM>(modulators.signals(), cortical_properties, cortical_scratch);
        step_area_leak::<NM>(cortical_scratch, cortical_internal);
    }

    const READS_SPIKE_TRAIN: bool = true;

    fn process_model_neuron_dynamics(
        processing_buffer: &mut CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
        burst_delta: &BurstDelta,
        layout_context: &NeuronLayoutOf<FIQ, NM>,
        neuron_linear_index: &CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
        cortical_properties: &NM::CorticalDataProperties,
        cortical_internal: &NM::CorticalDataInternal,
        cortical_scratch: &NM::CorticalDataScratch,
        neuron_internal: &mut NM::NeuronDataInternal,
        _neuron_scratch: &mut NM::NeuronDataScratch,
        neuron_variance: &mut NM::NeuronDataVariance,
        spike_train: SpikeTrain<'_>,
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
        take_in_burst::<NM>(cortical_scratch, &mut neuron_internal.leak_state, spike_train);

        // Fired recently, so all input is lost. There is no charge to keep, as firing left it at 0
        if rest_for_a_burst::<NM>(neuron_internal) {
            *processing_buffer = CorticalAreaNeuronPotential::QUANT_ZERO;
            return false;
        }

        let charge = *processing_buffer;
        let own_threshold = cortical_properties.firing_threshold + neuron_variance.firing_threshold_offset;
        let firing_threshold = scale_threshold::<NM>(own_threshold, cortical_scratch);
        let firing_threshold_limit = cortical_properties.firing_threshold_limit;
        let is_within_firing_window =
            charge >= firing_threshold && (firing_threshold_limit == CorticalAreaNeuronPotential::QUANT_ZERO || charge <= firing_threshold_limit);

        if is_within_firing_window {
            // The fires in a row come from the spike train, which ends with the burst before. Fires forced by
            // stimulation or replay are in it, so they count too
            let fire_limit = cortical_scratch.fire_spacing.map(|spacing| FireLimit { spacing, most_fires: cortical_properties.consecutive_fire_count_max });
            let fires_in_a_row = fire_limit.map_or(NM::FireCount::QUANT_ZERO, |limit| crate::spike_train::fires_in_a_row(spike_train, limit.spacing, limit.most_fires));
            if fire_limit.is_some_and(|limit| fires_in_a_row >= limit.most_fires) {
                // Checked before the chance, so a neuron that has to pause asks for nothing. The pause is
                // this one burst, after which the train has a gap and the count starts again
            } else if is_excited(cortical_scratch.excitability.quant_to_f32(), random) {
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
        keep_or_clear_charge::<NM>(processing_buffer, cortical_properties, cortical_scratch, &neuron_internal.leak_state);
        false
    }

    const FIRES_ONLY_WITH_INPUT: bool = true;

    fn process_model_neuron_without_input(
        processing_buffer: &mut CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
        cortical_properties: &NM::CorticalDataProperties,
        cortical_scratch: &NM::CorticalDataScratch,
        neuron_internal: &mut NM::NeuronDataInternal,
        _neuron_scratch: &mut NM::NeuronDataScratch,
        spike_train: SpikeTrain<'_>,
    ) {
        take_in_burst::<NM>(cortical_scratch, &mut neuron_internal.leak_state, spike_train);
        // A resting neuron only counts down. One that is not resting has a quiet burst, which leaves a gap in
        // its train and so ends a run
        if !rest_for_a_burst::<NM>(neuron_internal) {
            keep_or_clear_charge::<NM>(processing_buffer, cortical_properties, cortical_scratch, &neuron_internal.leak_state);
        }
    }

    fn is_lowered_by_negative_input(cortical_properties: &NM::CorticalDataProperties) -> bool {
        // The previous engine let an accumulating neuron ignore an input that is negative overall
        !cortical_properties.is_accumulating_charge
    }
}

/// The threshold of a neuron, with its offset, as the modulators of its area make it
#[inline(always)]
fn scale_threshold<NM: NMFeagiLegacyTrait>(
    own_threshold: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
    scratch: &NM::CorticalDataScratch,
) -> CorticalAreaNeuronPotential<NM::MembranePotentialQuant> {
    let scaled = CorticalAreaNeuronPotential::new(own_threshold.deref() * scratch.threshold_factor);
    // The floor also stands for a product that is not a number (infinity times 0)
    if scaled >= scratch.threshold_floor { scaled } else { scratch.threshold_floor }
}

/// Whether an area can have these properties: its constant leak and its homeostat are checked
pub fn accepts_properties<NM: NMFeagiLegacyTrait>(properties: &NMFeagiLegacyDataCorticalProperties<NM>) -> bool {
    let homeostat = properties.homeostat;
    // A leak that is only a share is not checked here
    if properties.constant_leak == CorticalAreaNeuronPotential::QUANT_ZERO && homeostat.is_none() {
        return true;
    }
    let constant_leak = properties.constant_leak.deref();
    LeakRegulationSettings { constant_leak, homeostat }.check(properties.leak_coefficient.deref()).is_ok()
}

/// What the neurons of an area read to decide whether to fire and what they keep. As in the previous engine, a value with a modulator
/// listed is kept within its limits, also while its factor is 1
fn set_area_terms<NM: NMFeagiLegacyTrait>(
    signals: impl Iterator<Item = ModulatorSignal>,
    properties: &NM::CorticalDataProperties,
    scratch: &mut NM::CorticalDataScratch,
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
    scratch.threshold_factor = number(threshold.unwrap_or(1.0));
    scratch.threshold_floor = CorticalAreaNeuronPotential::new(number(lowest));
    scratch.excitability = number(excitability);

    let own_constant = properties.constant_leak.quant_to_f32();
    // Any of these makes the leak more than the fixed share that `keep_or_clear_charge` takes by itself
    let is_more_than_a_share = own_constant != 0.0 || scratch.homeostat.is_some() || leak.is_some() || constant.is_some();
    scratch.leak = is_more_than_a_share.then(|| {
        let share_factor = leak.unwrap_or(1.0);
        LeakTerms {
            share: number((properties.leak_coefficient.quant_to_f32() * share_factor).clamp(0.0, 1.0)),
            share_factor: number(share_factor),
            constant_leak: number((own_constant * constant.unwrap_or(1.0)).max(0.0)),
        }
    });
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
    cortical_scratch: &NM::CorticalDataScratch,
    leak_state: &LeakNeuronState<NM>,
) {
    if !cortical_properties.is_accumulating_charge {
        *processing_buffer = CorticalAreaNeuronPotential::QUANT_ZERO;
    } else if let Some(terms) = &cortical_scratch.leak {
        let charge = leaked::<NM>(processing_buffer.quant_to_f32(), terms, cortical_scratch, leak_state);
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
    cortical_scratch: &NM::CorticalDataScratch,
    leak_state: &LeakNeuronState<NM>,
) -> f32 {
    let (mut share, mut current) = (terms.share.quant_to_f32(), 0.0);
    if let Some(homeostat) = &cortical_scratch.homeostat {
        let driven = step_leak_homeostat(homeostat, &cortical_scratch.homeostat_burst, &mut { *leak_state }, false);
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
    use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
    use connectome_basis::neuron_models::neuron_models::feagi_legacy::NMFeagiLegacyDataCorticalScratch;

    type NM = NMFeagiLegacyQuantStandard32Bit;

    /// Threshold factor, threshold floor and chance, as bits, of an area with this excitability and these modulator signals
    fn terms(excitability: f32, signals: &[(ModulatorKind, f32)]) -> [u32; 3] {
        let properties = plain_properties(excitability);
        let mut scratch = NMFeagiLegacyDataCorticalScratch::<NM>::default();
        let signals = signals.iter().map(|&(kind, signal)| ModulatorSignal { kind, signal });
        set_area_terms::<NM>(signals, &properties, &mut scratch);
        [scratch.threshold_factor, scratch.threshold_floor.deref(), scratch.excitability].map(f32::to_bits)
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
        let mut scratch = NMFeagiLegacyDataCorticalScratch::<NM>::default();
        scratch.threshold_factor = 0.0;
        let infinite = CorticalAreaNeuronPotential::new(f32::INFINITY);
        for floor in [0.0, f32::NEG_INFINITY] {
            scratch.threshold_floor = CorticalAreaNeuronPotential::new(floor);
            assert_eq!(scale_threshold::<NM>(infinite, &scratch).deref().to_bits(), floor.to_bits());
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
        let mut scratch = NMFeagiLegacyDataCorticalScratch::<NM>::default();
        let signals = signals.iter().map(|&(kind, signal)| ModulatorSignal { kind, signal });
        set_area_terms::<NM>(signals, &properties, &mut scratch);
        scratch.leak.map(|terms| [terms.share, terms.share_factor, terms.constant_leak])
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
