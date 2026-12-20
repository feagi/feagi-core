use crate::neuron_model_dynamics::{CPUParallelNeuronDynamics, NeuronCPUParallelDynamics};
use crate::shared_structs::AreaDraws;
use connectome_basis::neuron_layout::NeuronLayoutOf;
use connectome_basis::neuron_models::model_basis::{NeuronModel};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::NMMemoryFireHashingQuantKind;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::NMMemoryFireHashingTrait;
use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
use feagi_basis::BurstDelta;

impl<FIQ: FeagiIndexQuantization, NM: NeuronModel> NeuronCPUParallelDynamics<FIQ, NM>
for CPUParallelNeuronDynamics<FIQ, NMMemoryFireHashingQuantKind> where NM: NMMemoryFireHashingTrait {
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
        _draws: &AreaDraws,
    ) -> bool {
        use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::wrapped::*;

        // TODO extremely memory port, redo later

        /*
        // A refractory neuron stays at rest, and any incoming charge is lost
        if neuron_internal.refractory_countdown > Period::QUANT_ONE {
            neuron_internal.refractory_countdown -= Period::QUANT_ONE;
            *processing_buffer = CorticalAreaNeuronPotential::QUANT_ZERO;
            return false;
        }

        // The buffer holds the carried potential with this burst's input already integrated
        let potential = processing_buffer.deref();
        let firing_threshold =
            cortical_properties.firing_threshold;
        if potential >= firing_threshold {
            neuron_internal.refractory_countdown = cortical_properties.refractory_period;
            return true;
        }


         */
        false
    }
}
