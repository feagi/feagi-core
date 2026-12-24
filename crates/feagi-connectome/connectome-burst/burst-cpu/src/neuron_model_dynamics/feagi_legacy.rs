// Only the rayon engine calls it
#[cfg_attr(not(feature = "rayon"), allow(dead_code))]
pub(crate) mod leak_regulation;

use crate::neuron_model_dynamics::{CPUParallelNeuronDynamics, NeuronCPUAreaState, NeuronCPUParallelDynamics};
use crate::shared_structs::NeuronRandom;
use crate::modulator_dynamics::{ModulatorList, ModulatorSignal};
use self::leak_regulation::leak_by_share;
use connectome_basis::modulation::ModulatorKind;
use connectome_basis::neuron_layout::NeuronLayoutOf;
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::spike_train::SpikeTrain;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantKind;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::{NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyTrait};
use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
use feagi_basis::prelude::{QuantizedDecimalTrait, QuantizedDecimalUnwrappedTrait, QuantizedElementBase, QuantizedUnsignedIntegerTrait};
use feagi_basis::BurstDelta;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;

/// What the CPU engine keeps of an area of the legacy model. All of it is written again in every burst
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
}

impl<NM: NMFeagiLegacyTrait> Default for FeagiLegacyAreaState<NM> {
    fn default() -> Self {
        let one = CorticalAreaNeuronPotential::<NM::MembranePotentialQuant>::QUANT_ONE.deref();
        Self {
            threshold_factor: one,
            threshold_floor: CorticalAreaNeuronPotential::new(QuantizedDecimalTrait::from_quantization(f32::NEG_INFINITY)),
            excitability: one,
            fire_spacing: None,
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
    fn process_model_cortical_area_dynamics(
        layout_context: &NeuronLayoutOf<FIQ, NM>,
        modulators: ModulatorList<'_, FIQ::CorticalAreaIndexCountQuant>,
        cortical_properties: &NM::CorticalDataProperties,
        cortical_internal: &mut NM::CorticalDataInternal,
        cortical_scratch: &mut NM::CorticalDataScratch,
        area_state: &mut NM::AreaState,
    ) -> () {
        // Worked out once for the area in every burst, and read by each of its neurons
        set_firing_terms::<NM>(modulators.signals(), cortical_properties, area_state);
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
        area_state: &NM::AreaState,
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
            let fires_in_a_row = fire_limit.map_or(NM::FireCount::QUANT_ZERO, |limit| crate::spike_train::fires_in_a_row(spike_train, limit.spacing, limit.most_fires));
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
        keep_or_clear_charge::<NM>(processing_buffer, cortical_properties, cortical_scratch);
        false
    }

    const FIRES_ONLY_WITH_INPUT: bool = true;

    fn process_model_neuron_without_input(
        processing_buffer: &mut CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
        cortical_properties: &NM::CorticalDataProperties,
        cortical_scratch: &NM::CorticalDataScratch,
        _area_state: &NM::AreaState,
        neuron_internal: &mut NM::NeuronDataInternal,
        _neuron_scratch: &mut NM::NeuronDataScratch,
    ) {
        // A resting neuron only counts down. One that is not resting has a quiet burst, which leaves a gap in
        // its train and so ends a run
        if !rest_for_a_burst::<NM>(neuron_internal) {
            keep_or_clear_charge::<NM>(processing_buffer, cortical_properties, cortical_scratch);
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
    state: &FeagiLegacyAreaState<NM>,
) -> CorticalAreaNeuronPotential<NM::MembranePotentialQuant> {
    let scaled = CorticalAreaNeuronPotential::new(own_threshold.deref() * state.threshold_factor);
    // The floor also stands for a product that is not a number (infinity times 0)
    if scaled >= state.threshold_floor { scaled } else { state.threshold_floor }
}

/// What the neurons of an area read to decide whether to fire. As in the previous engine, a threshold or chance with a modulator
/// listed is kept within its limits, also while its factor is 1
fn set_firing_terms<NM: NMFeagiLegacyTrait>(
    signals: impl Iterator<Item = ModulatorSignal>,
    properties: &NM::CorticalDataProperties,
    state: &mut FeagiLegacyAreaState<NM>,
) {
    // None: no modulator of this is listed. Multiplied in the order of the list, as that decides the last digit
    let (mut threshold, mut chance) = (None::<f32>, None::<f32>);
    for ModulatorSignal { kind, signal } in signals {
        match kind {
            ModulatorKind::FiringThreshold => *threshold.get_or_insert(1.0) *= 1.0 + signal,
            ModulatorKind::FiringProbability => *chance.get_or_insert(1.0) *= 1.0 + signal,
            _ => {}
        }
    }
    // Without a modulator of the threshold a negative one stays as it is
    let lowest = if threshold.is_some() { 0.0 } else { f32::NEG_INFINITY };
    let own_chance = properties.excitability.quant_to_f32();
    let excitability = chance.map_or(own_chance, |factor| (own_chance * factor).clamp(0.0, 1.0));
    // Every field is named, as the state stays between bursts
    *state = FeagiLegacyAreaState {
        threshold_factor: NM::MembranePotentialQuant::from_quantization(threshold.unwrap_or(1.0)),
        threshold_floor: CorticalAreaNeuronPotential::new(NM::MembranePotentialQuant::from_quantization(lowest)),
        excitability: NM::MembranePotentialQuant::from_quantization(excitability),
        fire_spacing: fire_spacing::<NM>(properties),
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

/// How many bursts back a neuron of the legacy model looks at its own fires: as many as its fire limit needs. 0 where
/// the limit does nothing
pub fn spike_train_bursts<NM: NMFeagiLegacyTrait>(cortical_properties: &NMFeagiLegacyDataCorticalProperties<NM>) -> usize {
    let most_fires = cortical_properties.consecutive_fire_count_max.quant_to_usize();
    fire_spacing::<NM>(cortical_properties).map_or(0, |spacing| (spacing.quant_to_f32() as usize).saturating_mul(most_fires))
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

/// What a neuron that did not fire has left of its charge: the leaked rest if it accumulates, else nothing.
/// A neuron that leaks where its inputs are added up keeps all of it here
fn keep_or_clear_charge<NM: NMFeagiLegacyTrait>(
    processing_buffer: &mut CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
    cortical_properties: &NM::CorticalDataProperties,
    cortical_scratch: &NM::CorticalDataScratch,
) {
    if !cortical_properties.is_accumulating_charge {
        *processing_buffer = CorticalAreaNeuronPotential::QUANT_ZERO;
    } else if !cortical_scratch.leaks_with_inputs {
        leak_by_share(processing_buffer, CorticalAreaNeuronPotential::QUANT_ONE, cortical_properties.leak_coefficient);
    }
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
        let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
        let properties = NMFeagiLegacyDataCorticalProperties::<NM> {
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
        };
        let mut state = FeagiLegacyAreaState::<NM>::default();
        let signals = signals.iter().map(|&(kind, signal)| ModulatorSignal { kind, signal });
        set_firing_terms::<NM>(signals, &properties, &mut state);
        [state.threshold_factor, state.threshold_floor.deref(), state.excitability].map(f32::to_bits)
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
}

//endregion
