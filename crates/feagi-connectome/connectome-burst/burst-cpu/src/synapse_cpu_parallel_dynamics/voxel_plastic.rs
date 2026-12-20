use crate::synapse_cpu_parallel_dynamics::{AxonBundleLearningInputs, CPUParallelSynapseDynamics, SynapseCPUParallelDynamics};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::synapse_models::plasticity::{FiredInWindow, SynapseLearning};
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    PlasticityMode, SMV2VPlasticDataAxonBundleInternal, SMV2VPlasticDataAxonBundleProperties, SMV2VPlasticDataAxonBundleScratch,
    SMV2VPlasticDefinition, SMV2VPlasticQuantDefinition,
};
use connectome_basis::synapse_models::voxel_to_voxel::AxonBundleLocalSynapseIndex;
use feagi_basis::neurons::CorticalAreaNeuronPotential;
use feagi_basis::prelude::{QuantizedDecimalTrait, QuantizedDecimalUnwrappedTrait};
use feagi_basis::{BurstDelta, BurstIndex};

impl<FIQ: FeagiIndexQuantization, SM: SMV2VPlasticDefinition> SynapseCPUParallelDynamics<FIQ, SM>
    for CPUParallelSynapseDynamics<FIQ, SMV2VPlasticQuantDefinition>
{
    fn process_model_axon_bundle_dynamics(
        _burst_index: &BurstIndex,
        learning: &AxonBundleLearningInputs,
        axon_bundle_properties: &SMV2VPlasticDataAxonBundleProperties,
        axon_bundle_internal: &mut SMV2VPlasticDataAxonBundleInternal,
        axon_bundle_scratch: &mut SMV2VPlasticDataAxonBundleScratch<SM>,
    ) {
        let is_learning = axon_bundle_properties.mode != PlasticityMode::Off
            && !axon_bundle_internal.is_frozen
            && !learning.modulation.learning_rate().is_closed()
            && axon_bundle_scratch.rule().window().is_covered_by(learning.bursts_recorded);
        let needs_reward = axon_bundle_properties.mode == PlasticityMode::RewardGated;
        axon_bundle_scratch.start_burst(is_learning.then(|| learning.modulation.learning_signal(needs_reward)));
    }

    fn process_model_synapse_dynamics<SourceQuant: QuantizedDecimalUnwrappedTrait, DestinationQuant: QuantizedDecimalUnwrappedTrait>(
        source_potential: &CorticalAreaNeuronPotential<SourceQuant>,
        destination_potential: &mut CorticalAreaNeuronPotential<DestinationQuant>,
        _burst_index: &BurstIndex,
        _synapse_index: &AxonBundleLocalSynapseIndex<FIQ::SynapseIndexCountQuant>,
        axon_bundle_properties: &SMV2VPlasticDataAxonBundleProperties,
        _axon_bundle_internal: &SMV2VPlasticDataAxonBundleInternal,
        _axon_bundle_scratch: &SMV2VPlasticDataAxonBundleScratch<SM>,
        synapse_internal: &mut SynapseLearning<SM::Weight>,
        _synapse_scratch: &mut (),
        _synapse_variance: &(),
    ) {
        let weight = CorticalAreaNeuronPotential::<DestinationQuant>::from_quantization(synapse_internal.weight);
        let passed_on = CorticalAreaNeuronPotential::<DestinationQuant>::from_quantization(*source_potential) * weight;
        if axon_bundle_properties.is_inhibitory {
            *destination_potential -= passed_on;
        } else {
            *destination_potential += passed_on;
        }
    }

    #[inline]
    fn is_axon_bundle_learning(axon_bundle_scratch: &SMV2VPlasticDataAxonBundleScratch<SM>) -> bool {
        axon_bundle_scratch.step().is_some()
    }

    #[inline]
    fn process_model_synapse_learning(
        since_source_fired: &BurstDelta,
        since_destination_fired: &BurstDelta,
        axon_bundle_scratch: &SMV2VPlasticDataAxonBundleScratch<SM>,
        synapse_internal: &mut SynapseLearning<SM::Weight>,
    ) {
        let Some(step) = axon_bundle_scratch.step() else {
            return;
        };
        let window = axon_bundle_scratch.rule().window();
        let ends = FiredInWindow::new(window.contains(since_source_fired), window.contains(since_destination_fired));
        step.learn(synapse_internal, ends);
    }
}
