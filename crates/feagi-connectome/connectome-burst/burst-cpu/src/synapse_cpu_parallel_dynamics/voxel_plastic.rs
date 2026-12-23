use connectome_basis::spike_train::SpikeTrain;
use crate::synapse_cpu_parallel_dynamics::plasticity::{
    is_covered_by, learn_synapse, saw_fire, start_burst, AxonBundleLearningInputs, BurstSignal, FiredInWindow,
    LearningSynapseCPUParallelDynamics, PairRule,
};
use crate::synapse_cpu_parallel_dynamics::{CPUParallelSynapseDynamics, SynapseCPUParallelDynamics};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::synapse_models::plasticity::SynapseLearning;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    BurstLearning, PlasticityMode, SMV2VPlasticDataAxonBundleInternal, SMV2VPlasticDataAxonBundleProperties,
    SMV2VPlasticDataAxonBundleScratch, SMV2VPlasticDefinition, SMV2VPlasticQuantDefinition,
};
use connectome_basis::synapse_models::voxel_to_voxel::AxonBundleLocalSynapseIndex;
use feagi_basis::neurons::CorticalAreaNeuronPotential;
use feagi_basis::prelude::{QuantizedDecimalTrait, QuantizedDecimalUnwrappedTrait, QuantizedElementBase};
use feagi_basis::BurstIndex;

impl<FIQ: FeagiIndexQuantization, SM: SMV2VPlasticDefinition> SynapseCPUParallelDynamics<FIQ, SM>
    for CPUParallelSynapseDynamics<FIQ, SMV2VPlasticQuantDefinition>
{
    fn process_model_axon_bundle_dynamics(
        _burst_index: &BurstIndex,
        axon_bundle_properties: &SMV2VPlasticDataAxonBundleProperties,
        _axon_bundle_internal: &mut SMV2VPlasticDataAxonBundleInternal,
        axon_bundle_scratch: &mut SMV2VPlasticDataAxonBundleScratch<SM>,
    ) {
        axon_bundle_scratch.sign = if axon_bundle_properties.is_inhibitory {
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
        axon_bundle_scratch: &SMV2VPlasticDataAxonBundleScratch<SM>,
        synapse_internal: &mut SynapseLearning<SM::Weight>,
        _synapse_scratch: &mut (),
        _synapse_variance: &(),
    ) {
        let weight = CorticalAreaNeuronPotential::<DestinationQuant>::from_quantization(synapse_internal.weight);
        let sign = CorticalAreaNeuronPotential::<DestinationQuant>::from_quantization(axon_bundle_scratch.sign);
        *destination_potential += CorticalAreaNeuronPotential::<DestinationQuant>::from_quantization(*source_potential) * weight * sign;
    }
}

impl<FIQ: FeagiIndexQuantization, SM: SMV2VPlasticDefinition> LearningSynapseCPUParallelDynamics<FIQ, SM>
    for CPUParallelSynapseDynamics<FIQ, SMV2VPlasticQuantDefinition>
{
    fn prepare_model_learning(
        learning: &AxonBundleLearningInputs,
        axon_bundle_properties: &SMV2VPlasticDataAxonBundleProperties,
        axon_bundle_internal: &SMV2VPlasticDataAxonBundleInternal,
        axon_bundle_scratch: &mut SMV2VPlasticDataAxonBundleScratch<SM>,
    ) {
        let is_learning = axon_bundle_properties.mode != PlasticityMode::Off
            && !axon_bundle_internal.is_frozen
            && !learning.modulation.learning_rate().is_closed()
            && is_covered_by(axon_bundle_properties.rule.window, learning.bursts_recorded);
        let needs_reward = axon_bundle_properties.mode == PlasticityMode::RewardGated;
        start_burst(
            axon_bundle_scratch,
            &axon_bundle_properties.rule,
            is_learning.then(|| learning.modulation.learning_signal(needs_reward)),
        );
    }

    fn burst_learning(
        axon_bundle_properties: &SMV2VPlasticDataAxonBundleProperties,
        axon_bundle_scratch: &SMV2VPlasticDataAxonBundleScratch<SM>,
    ) -> (BurstLearning, bool) {
        (axon_bundle_scratch.learning, axon_bundle_properties.rule.is_associative)
    }

    #[inline]
    fn process_model_synapse_learning<P: PairRule, S: BurstSignal>(
        source: SpikeTrain<'_>,
        destination: SpikeTrain<'_>,
        axon_bundle_properties: &SMV2VPlasticDataAxonBundleProperties,
        axon_bundle_scratch: &SMV2VPlasticDataAxonBundleScratch<SM>,
        synapse_internal: &mut SynapseLearning<SM::Weight>,
    ) {
        let window = axon_bundle_properties.rule.window;
        let ends = FiredInWindow::new(saw_fire(window, source), saw_fire(window, destination));
        learn_synapse::<SM, P, S>(axon_bundle_scratch, synapse_internal, ends);
    }
}
