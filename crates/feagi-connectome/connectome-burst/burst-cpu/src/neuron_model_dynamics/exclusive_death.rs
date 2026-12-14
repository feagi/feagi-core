use crate::neuron_model_dynamics::{CPUParallelNeuronDynamics, NeuronCPUParallelDynamics};
use connectome_basis::neuron_model::neuron_layout::NeuronLayoutOf;
use connectome_basis::neuron_model::{NeuralBurstEngineDynamics, NeuronModel};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_models::neuron_models::models::exclusive_death::quantizations::NMExclusiveDeathQuantKind;
use connectome_models::neuron_models::models::exclusive_death::NMExclusiveDeathTrait;
use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
use feagi_basis::BurstDelta;

impl<FIQ: FeagiIndexQuantization, NM: NeuronModel> NeuronCPUParallelDynamics<FIQ, NM>
for CPUParallelNeuronDynamics<NMExclusiveDeathQuantKind> where NM: NMExclusiveDeathTrait {
    fn process_model_cortical_area_dynamics(
        layout_context: &NeuronLayoutOf<FIQ, NM>,
        cortical_properties: &NM::CorticalDataProperties,
        cortical_internal: &mut NM::CorticalDataInternal,
        cortical_scratch: &mut NM::CorticalDataScratch,
    ) -> () {
        // Nothing! This model doesnt care about cortical state!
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
        // Death type is in a sense a motor in that it outputs, albiet a special channel
        false // TODO a bit better
    }
}
