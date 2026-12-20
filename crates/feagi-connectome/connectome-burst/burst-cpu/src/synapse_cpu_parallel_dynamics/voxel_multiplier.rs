use crate::synapse_cpu_parallel_dynamics::{AxonBundleLearningInputs, CPUParallelSynapseDynamics, SynapseCPUParallelDynamics};
use connectome_basis::quantization_levels::FeagiIndexQuantization;
use connectome_basis::synapse_models::voxel_to_voxel::AxonBundleLocalSynapseIndex;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantDefinition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::{SMV2VMultiplierDataAxonBundleProperties, SMV2VMultiplierDefinition};
use feagi_basis::neurons::CorticalAreaNeuronPotential;
use feagi_basis::prelude::{QuantizedDecimalTrait, QuantizedDecimalUnwrappedTrait};
use feagi_basis::BurstIndex;

/*
impl<FIQ: FeagiIndexQuantization, SM: SMV2VMultiplierDefinition> SynapseBurstEngineDynamics<FIQ, SM>
for CPUParallelSynapseDynamics<FIQ, SMV2VMultiplierQuantDefinition> {}

 */

impl<FIQ: FeagiIndexQuantization, SM: SMV2VMultiplierDefinition> SynapseCPUParallelDynamics<FIQ, SM>
for CPUParallelSynapseDynamics<FIQ, SMV2VMultiplierQuantDefinition> {
    fn process_model_axon_bundle_dynamics(
        _burst_index: &BurstIndex,
        _learning: &AxonBundleLearningInputs,
        _axon_bundle_properties: &SMV2VMultiplierDataAxonBundleProperties<SM>,
        _axon_bundle_internal: &mut (),
        _axon_bundle_scratch: &mut (),
    ) {
        // Unused
    }

    fn process_model_synapse_dynamics<
        SourceQuant: QuantizedDecimalUnwrappedTrait,
        DestinationQuant: QuantizedDecimalUnwrappedTrait,
    >(
        source_potential: &CorticalAreaNeuronPotential<SourceQuant>,
        destination_potential: &mut CorticalAreaNeuronPotential<DestinationQuant>,
        _burst_index: &BurstIndex,
        _synapse_index: &AxonBundleLocalSynapseIndex<FIQ::SynapseIndexCountQuant>,
        axon_bundle_properties: &SMV2VMultiplierDataAxonBundleProperties<SM>,
        _axon_bundle_internal: &(),
        _axon_bundle_scratch: &(),
        _synapse_internal: &mut (),
        _synapse_scratch: &mut (),
        _synapse_variance: &SM::SynapseDataVariance,
    ) {
        let multiplier = CorticalAreaNeuronPotential::<DestinationQuant>::from_quantization(
            axon_bundle_properties.multiplier.dewrap()
        );
        *destination_potential += CorticalAreaNeuronPotential::<DestinationQuant>::from_quantization(*source_potential) * multiplier;
    }
}
