use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::synapse_functions::{
    VoxelToVoxelSynapseInternalGeneration, VoxelToVoxelSynapseScratchGeneration, VoxelToVoxelSynapseVarianceGeneration,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
#[cfg(feature = "alloc")]
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesisStorageOrGenerator;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapperEnum, VoxelToVoxelGeneratedSynapseMapping};
use crate::connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::AxonBundleLocalSynapseCount;

/// The axon bundle level data of a synaptogenesis generator, as a genome file holds it; the mapper is rebuilt from the rule and layouts.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(bound = "")]
pub struct VoxelToVoxelSynaptogenesisGeneratorParameters<SM>
where
    SM: SynapseV2VModelDefinition,
{
    pub axon_bundle_properties: SM::AxonBundleDataProperties,
    pub axon_bundle_internal: SM::AxonBundleDataInternal,
    pub axon_bundle_scratch: SM::AxonBundleDataScratch,
    pub axon_bundle_variance: SM::AxonBundleDataVariance,
}


#[derive(Debug)]
pub struct VoxelToVoxelSynaptogenesisGenerator<FIQ, SM>
where
    FIQ: FeagiIndexQuantization,
    SM: SynapseV2VModelDefinition,
{
    connectivity_rule_generator: ConnectivityRuleMapperEnum<FIQ>,
    parameters: VoxelToVoxelSynaptogenesisGeneratorParameters<SM>,
    _p: core::marker::PhantomData<(SM)>,
}

impl<FIQ, SM> VoxelToVoxelSynaptogenesisGenerator<FIQ, SM>
where
    FIQ: FeagiIndexQuantization,
    SM: SynapseV2VModelDefinition,
{
    pub fn new(
        connectivity_rule_generator: ConnectivityRuleMapperEnum<FIQ>,
        parameters: VoxelToVoxelSynaptogenesisGeneratorParameters<SM>,
    ) -> Self {
        Self {
            connectivity_rule_generator,
            parameters,
            _p: Default::default(),
        }
    }
}

impl<FIQ, SM> VoxelToVoxelSynaptogenesisGenerator<FIQ, SM>
where
    FIQ: FeagiIndexQuantization,
    SM: SynapseV2VModelDefinition,
{
    /// Copies out the parameters, leaving the connectivity rule mapper behind. Rebuilt with
    /// [`Self::new`] and a mapper
    pub fn copy_parameters(&self) -> VoxelToVoxelSynaptogenesisGeneratorParameters<SM> {
        self.parameters.clone()
    }
}

impl<FIQ, SM> VoxelToVoxelSynaptogenesisGenerator<FIQ, SM>
where
    FIQ: FeagiIndexQuantization,
    SM: SynapseV2VModelDefinition,
{
    /// Copies out the properties of the axon bundle, which is all a genome says about it
    pub fn copy_properties(&self) -> SM::AxonBundleDataProperties {
        self.parameters.axon_bundle_properties.clone()
    }
}

impl<FIQ, SM> VoxelToVoxelSynaptogenesis<FIQ, SM> for VoxelToVoxelSynaptogenesisGenerator<FIQ, SM>
where
    FIQ: FeagiIndexQuantization,
    SM: SynapseV2VModelDefinition,
{
    fn get_number_synapses_to_allocate(&self) -> AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant> {
        self.connectivity_rule_generator.number_of_neuron_pairs()
    }
    fn connectivity_rule(&self) -> &ConnectivityRuleMapperEnum<FIQ> {
        &self.connectivity_rule_generator
    }
    fn axon_bundle_properties(&self) -> &SM::AxonBundleDataProperties {
        &self.parameters.axon_bundle_properties
    }
    fn axon_bundle_internal(&self) -> &SM::AxonBundleDataInternal {
        &self.parameters.axon_bundle_internal
    }
    fn axon_bundle_scratch(&self) -> &SM::AxonBundleDataScratch {
        &self.parameters.axon_bundle_scratch
    }
    fn axon_bundle_variance(&self) -> &SM::AxonBundleDataVariance {
        &self.parameters.axon_bundle_variance
    }
    fn has_synapse_internal_data() -> bool {
        <SM::SynapseInternalGeneration<FIQ> as VoxelToVoxelSynapseInternalGeneration<FIQ, SM>>::HAS_INTERNAL
    }
    fn has_synapse_scratch_data() -> bool {
        <SM::SynapseScratchGeneration<FIQ> as VoxelToVoxelSynapseScratchGeneration<FIQ, SM>>::HAS_SCRATCH
    }
    fn has_synapse_variance_data() -> bool {
        <SM::SynapseVarianceGeneration<FIQ> as VoxelToVoxelSynapseVarianceGeneration<FIQ, SM>>::HAS_VARIANCE
    }

    fn spawn_synapse_data_at(
        &self,
        synapse_mapping: &VoxelToVoxelGeneratedSynapseMapping<FIQ>,
    ) -> (SM::SynapseDataInternal, SM::SynapseDataScratch, SM::SynapseDataVariance) {
        let source_layout = self.connectivity_rule_generator.source_layout();
        let destination_layout = self.connectivity_rule_generator.destination_layout();
        let internal = <SM::SynapseInternalGeneration<FIQ> as VoxelToVoxelSynapseInternalGeneration<FIQ, SM>>
            ::generate_synapse_internal(synapse_mapping, source_layout, destination_layout, &self.parameters.axon_bundle_properties);
        let scratch = <SM::SynapseScratchGeneration<FIQ> as VoxelToVoxelSynapseScratchGeneration<FIQ, SM>>
            ::generate_synapse_scratch(synapse_mapping, source_layout, destination_layout);
        let variance = <SM::SynapseVarianceGeneration<FIQ> as VoxelToVoxelSynapseVarianceGeneration<FIQ, SM>>
            ::generate_synapse_variance(synapse_mapping, source_layout, destination_layout, &self.parameters.axon_bundle_variance);
        (internal, scratch, variance)
    }

    fn into_axon_bundle_data(self) -> (SM::AxonBundleDataProperties, SM::AxonBundleDataInternal, SM::AxonBundleDataScratch, SM::AxonBundleDataVariance) {
        (self.parameters.axon_bundle_properties, self.parameters.axon_bundle_internal, self.parameters.axon_bundle_scratch, self.parameters.axon_bundle_variance)
    }

    #[cfg(feature = "alloc")]
    fn into_storage_or_generator_enum(self) -> VoxelToVoxelSynaptogenesisStorageOrGenerator<FIQ, SM> {
        VoxelToVoxelSynaptogenesisStorageOrGenerator::Generator(self)
    }
}
