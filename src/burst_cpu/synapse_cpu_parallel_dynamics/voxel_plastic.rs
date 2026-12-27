use crate::connectome_basis::spike_train::SpikeTrain;
use crate::burst_cpu::synapse_cpu_parallel_dynamics::plasticity::{
    is_covered_by, learn_synapse, saw_fire, start_burst, AxonBundleLearningInputs, BurstLearning, BurstSignal, FiredInWindow,
    LearningSynapseCPUParallelDynamics, PairRule, PlasticBundleState,
};
use crate::burst_cpu::synapse_cpu_parallel_dynamics::{CPUParallelSynapseDynamics, SynapseCPUBundleState, SynapseCPUParallelDynamics};
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::plasticity::SynapseLearning;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    PlasticityMode, SMV2VPlasticDataAxonBundleInternal, SMV2VPlasticDataAxonBundleProperties, SMV2VPlasticDefinition,
    SMV2VPlasticQuantDefinition,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::AxonBundleLocalSynapseIndex;
use crate::basis::neurons::CorticalAreaNeuronPotential;
use crate::basis::prelude::{QuantizedDecimalTrait, QuantizedDecimalUnwrappedTrait, QuantizedElementBase};
use crate::basis::BurstIndex;

impl SynapseCPUBundleState for SMV2VPlasticFloat32Definition {
    type BundleState = PlasticBundleState<<Self as SMV2VPlasticDefinition>::Weight>;
}

/// The plastic models, each with the state of its weight type
pub trait SMV2VPlasticCPUDefinition:
    SMV2VPlasticDefinition + SynapseCPUBundleState<BundleState = PlasticBundleState<<Self as SMV2VPlasticDefinition>::Weight>>
{
}

impl<SM> SMV2VPlasticCPUDefinition for SM where
    SM: SMV2VPlasticDefinition + SynapseCPUBundleState<BundleState = PlasticBundleState<<SM as SMV2VPlasticDefinition>::Weight>>
{
}

impl<FIQ: FeagiIndexQuantization, SM: SMV2VPlasticCPUDefinition> SynapseCPUParallelDynamics<FIQ, SM>
    for CPUParallelSynapseDynamics<FIQ, SMV2VPlasticQuantDefinition>
{
    fn process_model_axon_bundle_dynamics(
        _burst_index: &BurstIndex,
        axon_bundle_properties: &SMV2VPlasticDataAxonBundleProperties,
        _axon_bundle_internal: &mut SMV2VPlasticDataAxonBundleInternal,
        _axon_bundle_scratch: &mut (),
        bundle_state: &mut PlasticBundleState<SM::Weight>,
    ) {
        bundle_state.sign = if axon_bundle_properties.is_inhibitory {
            SM::Weight::QUANT_NEGATIVE_ONE
        } else {
            SM::Weight::QUANT_ONE
        };
    }

    fn process_model_synapse_dynamics<SourceQuant: QuantizedDecimalUnwrappedTrait, DestinationQuant: QuantizedDecimalUnwrappedTrait>(
        source_potential: &CorticalAreaNeuronPotential<SourceQuant>,
        destination_potential: &mut CorticalAreaNeuronPotential<DestinationQuant>,
        _burst_index: &BurstIndex,
        _synapse_index: &AxonBundleLocalSynapseIndex<FIQ::SynapseIndexCountQuant>,
        _axon_bundle_properties: &SMV2VPlasticDataAxonBundleProperties,
        _axon_bundle_internal: &SMV2VPlasticDataAxonBundleInternal,
        _axon_bundle_scratch: &(),
        bundle_state: &PlasticBundleState<SM::Weight>,
        synapse_internal: &mut SynapseLearning<SM::Weight>,
        _synapse_scratch: &mut (),
        _synapse_variance: &(),
    ) {
        let weight = CorticalAreaNeuronPotential::<DestinationQuant>::from_quantization(synapse_internal.weight);
        let sign = CorticalAreaNeuronPotential::<DestinationQuant>::from_quantization(bundle_state.sign);
        *destination_potential += CorticalAreaNeuronPotential::<DestinationQuant>::from_quantization(*source_potential) * weight * sign;
    }
}

impl<FIQ: FeagiIndexQuantization, SM: SMV2VPlasticCPUDefinition> LearningSynapseCPUParallelDynamics<FIQ, SM>
    for CPUParallelSynapseDynamics<FIQ, SMV2VPlasticQuantDefinition>
{
    fn prepare_model_learning(
        learning: &AxonBundleLearningInputs,
        axon_bundle_properties: &SMV2VPlasticDataAxonBundleProperties,
        axon_bundle_internal: &SMV2VPlasticDataAxonBundleInternal,
        _axon_bundle_scratch: &mut (),
        bundle_state: &mut PlasticBundleState<SM::Weight>,
    ) {
        let is_learning = axon_bundle_properties.mode != PlasticityMode::Off
            && !axon_bundle_internal.is_frozen
            && !learning.modulation.learning_rate().is_closed()
            && is_covered_by(axon_bundle_properties.rule.window, learning.bursts_recorded);
        let needs_reward = axon_bundle_properties.mode == PlasticityMode::RewardGated;
        start_burst(
            bundle_state,
            &axon_bundle_properties.rule,
            is_learning.then(|| learning.modulation.learning_signal(needs_reward)),
        );
    }

    fn burst_learning(
        axon_bundle_properties: &SMV2VPlasticDataAxonBundleProperties,
        _axon_bundle_scratch: &(),
        bundle_state: &PlasticBundleState<SM::Weight>,
    ) -> (BurstLearning, bool) {
        (bundle_state.learning, axon_bundle_properties.rule.is_associative)
    }

    #[inline]
    fn process_model_synapse_learning<P: PairRule, S: BurstSignal>(
        source: SpikeTrain<'_>,
        destination: SpikeTrain<'_>,
        axon_bundle_properties: &SMV2VPlasticDataAxonBundleProperties,
        _axon_bundle_scratch: &(),
        bundle_state: &PlasticBundleState<SM::Weight>,
        synapse_internal: &mut SynapseLearning<SM::Weight>,
    ) {
        let window = axon_bundle_properties.rule.window;
        let ends = FiredInWindow::new(saw_fire(window, source), saw_fire(window, destination));
        learn_synapse::<SM, P, S>(bundle_state, synapse_internal, ends);
    }
}
