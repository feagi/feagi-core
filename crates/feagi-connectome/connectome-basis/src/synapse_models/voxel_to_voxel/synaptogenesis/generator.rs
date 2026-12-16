use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::synaptogenesis::synapse_functions::{
    VoxelToVoxelSynapseInternalGeneration, VoxelToVoxelSynapseScratchGeneration, VoxelToVoxelSynapseVarianceGeneration,
};
use crate::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::synapse_models::voxel_to_voxel::voxel_to_voxel_connectivity_rule_generator::VoxelToVoxelConnectivityRuleGeneratorEnum;
use crate::synapse_models::voxel_to_voxel::VoxelToVoxelSynapseModelDefinition;
use crate::synapse_models::wrapped_indexing::AxonBundleLocalSynapseCount;

//region Spawner
pub struct VoxelToVoxelSynaptogenesisGenerator<FIQ, SM, SIG>
where
    FIQ: FeagiIndexQuantization,
    SM: VoxelToVoxelSynapseModelDefinition,
    SIG: VoxelToVoxelSynapseInternalGeneration<FIQ, SM>,
{
    connectivity_rule_generator: VoxelToVoxelConnectivityRuleGeneratorEnum<FIQ>,
    axon_bundle_properties: SM::AxonBundleDataProperties,
    axon_bundle_internal: SM::AxonBundleDataInternal,
    axon_bundle_scratch: SM::AxonBundleDataScratch,
    axon_bundle_variance: SM::AxonBundleDataVariance,
    _p: core::marker::PhantomData<(SM, SIG)>,
}

impl<FIQ, SM, SIG> VoxelToVoxelSynaptogenesisGenerator<FIQ, SM, SIG>
where
    FIQ: FeagiIndexQuantization,
    SM: VoxelToVoxelSynapseModelDefinition,
    SIG: VoxelToVoxelSynapseInternalGeneration<FIQ, SM>,
{
    pub fn new(
        connectivity_rule_generator: VoxelToVoxelConnectivityRuleGeneratorEnum<FIQ>,
        axon_bundle_properties: SM::AxonBundleDataProperties,
        axon_bundle_internal: SM::AxonBundleDataInternal,
        axon_bundle_scratch: SM::AxonBundleDataScratch,
        axon_bundle_variance: SM::AxonBundleDataVariance,
    ) -> Self {
        Self {
            connectivity_rule_generator,
            axon_bundle_properties,
            axon_bundle_internal,
            axon_bundle_scratch,
            axon_bundle_variance,
            _p: Default::default(),
        }
    }
}

impl<FIQ, SM, SIG> VoxelToVoxelSynaptogenesis<FIQ, SM> for VoxelToVoxelSynaptogenesisGenerator<FIQ, SM, SIG>
where
    FIQ: FeagiIndexQuantization,
    SM: VoxelToVoxelSynapseModelDefinition,
    SIG: VoxelToVoxelSynapseInternalGeneration<FIQ, SM>,
{
    fn get_number_synapses_to_allocate(&self) -> AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant> {
        self.connectivity_rule_generator.number_of_neuron_pairs()
    }
    fn axon_bundle_properties(&self) -> &SM::AxonBundleDataProperties {
        &self.axon_bundle_properties
    }
    fn axon_bundle_internal(&self) -> &SM::AxonBundleDataInternal {
        &self.axon_bundle_internal
    }
    fn axon_bundle_scratch(&self) -> &SM::AxonBundleDataScratch {
        &self.axon_bundle_scratch
    }
    fn axon_bundle_variance(&self) -> &SM::AxonBundleDataVariance {
        &self.axon_bundle_variance
    }
    fn has_synapse_internal_data() -> bool {
        SIG::HAS_INTERNAL
    }
    fn has_synapse_scratch_data() -> bool {
        <SM::SynapseScratchGeneration<FIQ> as VoxelToVoxelSynapseScratchGeneration<FIQ, SM>>::HAS_SCRATCH
    }
    fn has_synapse_variance_data() -> bool {
        <SM::SynapseVarianceGeneration<FIQ> as VoxelToVoxelSynapseVarianceGeneration<FIQ, SM>>::HAS_VARIANCE
    }
}
