use crate::neuron_model_dynamics::{CPUParallelNeuronDynamics, NeuronCPUParallelDynamics};
use crate::shared_structs::AreaDraws;
use connectome_basis::neuron_layout::NeuronLayoutOf;
use connectome_basis::neuron_models::model_basis::{NeuronModel};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantKind;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::NMFeagiLegacyTrait;
use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
use feagi_basis::prelude::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait};
use feagi_basis::BurstDelta;

impl<FIQ: FeagiIndexQuantization, NM: NeuronModel> NeuronCPUParallelDynamics<FIQ, NM>
for CPUParallelNeuronDynamics<FIQ, NMFeagiLegacyQuantKind> where NM: NMFeagiLegacyTrait {
    fn process_model_cortical_area_dynamics(
        layout_context: &NeuronLayoutOf<FIQ, NM>,
        cortical_properties: &NM::CorticalDataProperties,
        cortical_internal: &mut NM::CorticalDataInternal,
        cortical_scratch: &mut NM::CorticalDataScratch,
    ) -> () {
        // Unused
        ()
    }

    fn process_model_neuron_dynamics(
        processing_buffer: &mut CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
        burst_delta: &BurstDelta,
        layout_context: &NeuronLayoutOf<FIQ, NM>,
        neuron_linear_index: &CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
        cortical_properties: &NM::CorticalDataProperties,
        cortical_internal: &NM::CorticalDataInternal,
        cortical_scratch: &NM::CorticalDataScratch,
        neuron_internal: &mut NM::NeuronDataInternal,
        neuron_scratch: &mut NM::NeuronDataScratch,
        neuron_variance: &mut NM::NeuronDataVariance,
        draws: &AreaDraws,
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
        if rest_for_a_burst::<NM>(neuron_internal, neuron_scratch, cortical_properties) {
            *processing_buffer = CorticalAreaNeuronPotential::QUANT_ZERO;
            return false;
        }

        let charge = *processing_buffer;
        let firing_threshold = cortical_properties.firing_threshold + neuron_variance.firing_threshold_offset;
        let firing_threshold_limit = cortical_properties.firing_threshold_limit;
        let is_within_firing_window =
            charge >= firing_threshold && (firing_threshold_limit == CorticalAreaNeuronPotential::QUANT_ZERO || charge <= firing_threshold_limit);

        if is_within_firing_window {
            let fire_limit = cortical_properties.consecutive_fire_count_max;
            if fire_limit > 0 && neuron_scratch.consecutive_fires >= fire_limit {
                // Checked before the chance, so a neuron that has to pause never draws. The pause is
                // this one burst, and falls through to the count starting again
            } else if is_excited(cortical_properties.excitability.quant_to_f32(), draws, neuron_linear_index.quant_to_usize()) {
                // The charge is left as the outgoing potential, and is cleared once the synapses read it
                neuron_internal.refractory_countdown = cortical_properties.refractory_period;
                if fire_limit > 0 {
                    neuron_scratch.consecutive_fires += 1;
                    if neuron_scratch.consecutive_fires >= fire_limit {
                        neuron_internal.refractory_countdown += cortical_properties.snooze_period;
                    }
                }
                return true;
            }
        }

        // Not firing, with a burst in which it did not rest either, so a run of fires is over
        neuron_scratch.consecutive_fires = 0;
        keep_or_clear_charge::<NM>(processing_buffer, cortical_properties, cortical_scratch);
        false
    }

    const FIRES_ONLY_WITH_INPUT: bool = true;

    fn process_model_neuron_without_input(
        processing_buffer: &mut CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
        cortical_properties: &NM::CorticalDataProperties,
        cortical_scratch: &NM::CorticalDataScratch,
        neuron_internal: &mut NM::NeuronDataInternal,
        neuron_scratch: &mut NM::NeuronDataScratch,
    ) {
        // A resting neuron only counts down, and keeps its count of fires unless the rest ends with
        // that count at the limit. One that is not resting has a quiet burst, which ends a run
        if !rest_for_a_burst::<NM>(neuron_internal, neuron_scratch, cortical_properties) {
            neuron_scratch.consecutive_fires = 0;
            keep_or_clear_charge::<NM>(processing_buffer, cortical_properties, cortical_scratch);
        }
    }

    fn is_lowered_by_negative_input(cortical_properties: &NM::CorticalDataProperties) -> bool {
        // The previous engine let an accumulating neuron ignore an input that is negative overall
        !cortical_properties.is_accumulating_charge
    }
}

/// Counts a rest down by a burst, if the neuron is resting. Gives true if it was. A run of fires that
/// ends its rest at the fire limit is over, as the snooze has been served
fn rest_for_a_burst<NM: NMFeagiLegacyTrait>(
    neuron_internal: &mut NM::NeuronDataInternal,
    neuron_scratch: &mut NM::NeuronDataScratch,
    cortical_properties: &NM::CorticalDataProperties,
) -> bool {
    if neuron_internal.refractory_countdown <= Period::QUANT_ZERO {
        return false;
    }
    neuron_internal.refractory_countdown -= Period::QUANT_ONE;
    let fire_limit = cortical_properties.consecutive_fire_count_max;
    if neuron_internal.refractory_countdown <= Period::QUANT_ZERO && fire_limit > 0 && neuron_scratch.consecutive_fires >= fire_limit {
        neuron_scratch.consecutive_fires = 0;
    }
    true
}

/// What a neuron that did not fire has left of its charge: the leaked rest if it accumulates, else nothing.
/// Takes the scratch of the area, so the leak can come from there later
fn keep_or_clear_charge<NM: NMFeagiLegacyTrait>(
    processing_buffer: &mut CorticalAreaNeuronPotential<NM::MembranePotentialQuant>,
    cortical_properties: &NM::CorticalDataProperties,
    _cortical_scratch: &NM::CorticalDataScratch,
) {
    if cortical_properties.is_accumulating_charge {
        *processing_buffer *= CorticalAreaNeuronPotential::QUANT_ONE - cortical_properties.leak_coefficient;
    } else {
        *processing_buffer = CorticalAreaNeuronPotential::QUANT_ZERO;
    }
}

/// If a neuron able to fire does, which it has a chance of `excitability` (0 to 1) to
fn is_excited(excitability: f32, draws: &AreaDraws, local_index: usize) -> bool {
    // The same cut offs as the previous engine, and only drawing in between
    excitability >= 0.999 || (excitability > 0.0 && draws.for_neuron(local_index).happens(excitability))
}
