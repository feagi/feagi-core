use crate::neuron_model_dynamics::{add_signals, CPUParallelNeuronDynamics, NeuronCPUParallelDynamics};
use crate::shared_structs::NeuronRandom;
use burst_basis::neuron_io::NeuronSignal;
use connectome_basis::modulation::FiringFactors;
use connectome_basis::neuron_layout::NeuronLayoutOf;
use connectome_basis::neuron_models::model_basis::{NeuronModel};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::spike_train::SpikeTrain;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantKind;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::{NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyTrait};
use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
use feagi_basis::prelude::{QuantizedDecimalTrait, QuantizedDecimalUnwrappedTrait, QuantizedElementBase, QuantizedUnsignedIntegerTrait};
use feagi_basis::BurstDelta;

impl<FIQ: FeagiIndexQuantization, NM: NeuronModel> NeuronCPUParallelDynamics<FIQ, NM>
for CPUParallelNeuronDynamics<FIQ, NMFeagiLegacyQuantKind> where NM: NMFeagiLegacyTrait {
    fn process_model_cortical_area_dynamics(
        layout_context: &NeuronLayoutOf<FIQ, NM>,
        firing_factors: FiringFactors,
        cortical_properties: &NM::CorticalDataProperties,
        cortical_internal: &mut NM::CorticalDataInternal,
        cortical_scratch: &mut NM::CorticalDataScratch,
    ) -> () {
        // Worked out once for the area, and used by each of its neurons
        cortical_scratch.firing_factors = Some(firing_factors);
    }

    fn process_model_cortical_area_properties(cortical_properties: &NM::CorticalDataProperties, cortical_scratch: &mut NM::CorticalDataScratch) {
        cortical_scratch.fire_spacing = fire_spacing::<NM>(cortical_properties);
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

        // Fired recently, so all input is lost. There is no charge to keep, as firing left it at 0
        if rest_for_a_burst::<NM>(neuron_internal) {
            *processing_buffer = CorticalAreaNeuronPotential::QUANT_ZERO;
            return false;
        }

        let charge = *processing_buffer;
        let mut firing_threshold = cortical_properties.firing_threshold + neuron_variance.firing_threshold_offset;
        let mut excitability = cortical_properties.excitability.quant_to_f32();
        if let Some(factors) = cortical_scratch.firing_factors {
            (firing_threshold, excitability) = modulate_firing::<NM>(factors, firing_threshold, excitability);
        }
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
            } else if is_excited(excitability, random) {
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

/// The threshold of a neuron, with its offset, and its chance to fire, as the modulators of its area make them. As in the previous engine,
/// each is kept within its limits if a modulator of it is listed, also while the factor is 1. The upper limit of the threshold stays
fn modulate_firing<NM: NMFeagiLegacyTrait>(
    factors: FiringFactors,
    threshold: CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
    excitability: f32,
) -> (CorticalAreaNeuronPotential<NM::MembranePotentialQuant>, f32) {
    let threshold = factors.threshold.map_or(threshold, |factor| {
        CorticalAreaNeuronPotential::new(NM::MembranePotentialQuant::from_quantization((threshold.quant_to_f32() * factor).max(0.0)))
    });
    let excitability = factors.chance.map_or(excitability, |factor| (excitability * factor).clamp(0.0, 1.0));
    (threshold, excitability)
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
        *processing_buffer *= CorticalAreaNeuronPotential::QUANT_ONE - cortical_properties.leak_coefficient;
    }
}

/// If a neuron able to fire does, which it has a chance of `excitability` (0 to 1) to
fn is_excited(excitability: f32, random: NeuronRandom) -> bool {
    // The same cut offs as the previous engine, and only asking in between
    excitability >= 0.999 || (excitability > 0.0 && random.get().happens(excitability))
}
