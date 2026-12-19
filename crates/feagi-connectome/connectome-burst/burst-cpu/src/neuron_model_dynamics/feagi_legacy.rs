use crate::neuron_model_dynamics::{CPUParallelNeuronDynamics, NeuronCPUParallelDynamics};
use connectome_basis::neuron_layout::NeuronLayoutOf;
use connectome_basis::neuron_models::model_basis::{NeuronModel};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantKind;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::NMFeagiLegacyTrait;
use core::cell::Cell;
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
    ) -> bool {
        // Replicates the dynamics of the previous FEAGI engine (`process_single_neuron` in its
        // `neural_dynamics.rs`), which per burst are V = V * (1 - leak) + input, firing if V is at least
        // the threshold. That engine only looked at neurons getting input, while these run every burst
        // with the input already added to the charge kept from the last one. So here the leak of a burst
        // is applied at its end.
        //
        // Not replicated, as nothing given to this function allows it:
        // TODO the consecutive fire limit, and the snooze period after reaching it. Needs a per neuron
        //  count of consecutive fires
        // TODO an accumulating neuron ignoring its input if that is negative overall. Needs the input
        //  separate from the charge kept
        // TODO a neuron holding enough charge to fire, but that could not (due to its excitability or the
        //  threshold limit), only trying again once it gets input. Needs to know if it got any
        // The leak variability is not used, but neither did the previous engine

        // Fired recently, so all input is lost. There is no charge to keep, as firing left it at 0
        if neuron_internal.refractory_countdown > Period::QUANT_ZERO {
            neuron_internal.refractory_countdown -= Period::QUANT_ONE;
            *processing_buffer = CorticalAreaNeuronPotential::QUANT_ZERO;
            return false;
        }

        // Without any charge the neuron got no input, so can't fire even if its threshold is 0 or less
        let charge = *processing_buffer;
        let firing_threshold = cortical_properties.firing_threshold + neuron_variance.firing_threshold_offset;
        let firing_threshold_limit = cortical_properties.firing_threshold_limit;
        let is_within_firing_window = charge != CorticalAreaNeuronPotential::QUANT_ZERO
            && charge >= firing_threshold
            && (firing_threshold_limit == CorticalAreaNeuronPotential::QUANT_ZERO || charge <= firing_threshold_limit);

        if is_within_firing_window && is_excited(cortical_properties.excitability.quant_to_f32(), neuron_linear_index.quant_to_u32_unchecked()) {
            // The charge is left as the outgoing potential, and is cleared once the synapses read it
            neuron_internal.refractory_countdown = cortical_properties.refractory_period;
            return true;
        }

        if cortical_properties.is_accumulating_charge {
            *processing_buffer *= CorticalAreaNeuronPotential::QUANT_ONE - cortical_properties.leak_coefficient;
        } else {
            *processing_buffer = CorticalAreaNeuronPotential::QUANT_ZERO;
        }
        false
    }
}

/// If a neuron able to fire does, which it has a chance of `excitability` (0 to 1) to
fn is_excited(excitability: f32, neuron_index: u32) -> bool {
    // The same cut offs as the previous engine
    if excitability >= 0.999 {
        return true;
    }
    if excitability <= 0.0 {
        return false;
    }

    // TODO use the burst index like the previous engine did once it is available here, so that the same
    //  neurons fire every run. Until then this counts draws, which depend on how threads split the work
    thread_local! {
        static DRAWS: Cell<u32> = const { Cell::new(0) };
    }
    let draw = DRAWS.get();
    DRAWS.set(draw.wrapping_add(1));

    // PCG hash
    let seed = neuron_index.wrapping_mul(2654435761).wrapping_add(draw.wrapping_mul(1597334677));
    let state = seed.wrapping_mul(747796405).wrapping_add(2891336453);
    let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(277803737);
    let random = ((word >> 22) ^ word) as f32 / 4294967296.0;
    random < excitability
}
