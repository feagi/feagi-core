use serde::{Deserialize, Serialize};
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::SynapseModelParameters;
use crate::synapse_models::voxel_to_voxel::synaptogenesis::{VoxelToVoxelSynaptogenesis, VoxelToVoxelSynaptogenesisStorageOrGenerator, VoxelToVoxelSynaptogenesisValidationError};
use crate::synapse_models::voxel_to_voxel::synaptogenesis::synapse_functions::{VoxelToVoxelSynapseScratchGeneration, VoxelToVoxelSynapseVarianceGeneration};
use crate::synapse_models::voxel_to_voxel::voxel_to_voxel_connectivity_rule_generator::{VoxelToVoxelConnectivityRuleGeneratorEnum, VoxelToVoxelGeneratedSynapseMapping};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::synapse_models::voxel_to_voxel::VoxelToVoxelSynapseModelDefinition;
use crate::synapse_models::wrapped_indexing::AxonBundleLocalSynapseCount;

/// The minimum needed to rebuild a voxel mapping entry directly as it was.
pub struct VoxelToVoxelSynaptogenesisStorage<FIQ: FeagiIndexQuantization, SM: VoxelToVoxelSynapseModelDefinition> {
    synapse_internal_data: VoxelToVoxelSynapseInternalStorage<SM>,
    connectivity_rule_generator: VoxelToVoxelConnectivityRuleGeneratorEnum<FIQ>,
    axon_bundle_properties: SM::AxonBundleDataProperties,
    axon_bundle_internal: SM::AxonBundleDataInternal,
    axon_bundle_scratch: SM::AxonBundleDataScratch,
    axon_bundle_variance: SM::AxonBundleDataVariance,
}

// NOTE: `check_against_rule` ensures the internal data matches what the rule produces

impl<FIQ: FeagiIndexQuantization, SM: VoxelToVoxelSynapseModelDefinition> VoxelToVoxelSynaptogenesisStorage<FIQ, SM> {
    pub fn new(
        synapse_internal_data: VoxelToVoxelSynapseInternalStorage<SM>,
        connectivity_rule_generator: VoxelToVoxelConnectivityRuleGeneratorEnum<FIQ>,
        axon_bundle_properties: SM::AxonBundleDataProperties,
        axon_bundle_internal: SM::AxonBundleDataInternal,
        axon_bundle_scratch: SM::AxonBundleDataScratch,
        axon_bundle_variance: SM::AxonBundleDataVariance,
    ) -> Self {
        Self {
            synapse_internal_data,
            connectivity_rule_generator,
            axon_bundle_properties,
            axon_bundle_internal,
            axon_bundle_scratch,
            axon_bundle_variance,
        }
    }
}

impl<FIQ: FeagiIndexQuantization, SM: VoxelToVoxelSynapseModelDefinition>
VoxelToVoxelSynaptogenesis<FIQ, SM> for
VoxelToVoxelSynaptogenesisStorage<FIQ, SM>
{
    fn get_number_synapses_to_allocate(&self) -> AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant> {
        self.connectivity_rule_generator.number_of_neuron_pairs()
    }

    fn connectivity_rule(&self) -> &VoxelToVoxelConnectivityRuleGeneratorEnum<FIQ> {
        &self.connectivity_rule_generator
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
        // The internal data is stored rather than generated, so it exists unless the model has none
        !<SM::SynapseDataInternal as SynapseModelParameters<SM>>::CAN_SKIP
    }

    fn has_synapse_scratch_data() -> bool {
        <SM::SynapseScratchGeneration<FIQ> as VoxelToVoxelSynapseScratchGeneration<FIQ, SM>>::HAS_SCRATCH
    }

    fn has_synapse_variance_data() -> bool {
        <SM::SynapseVarianceGeneration<FIQ> as VoxelToVoxelSynapseVarianceGeneration<FIQ, SM>>::HAS_VARIANCE
    }

    fn check_against_rule(&self) -> Result<(), VoxelToVoxelSynaptogenesisValidationError> {
        let expected = self.connectivity_rule_generator.number_of_neuron_pairs().quant_to_usize();
        let actual = self.synapse_internal_data.0.len();
        if expected != actual {
            return Err(VoxelToVoxelSynaptogenesisValidationError::StorageSizeMismatch { expected, actual });
        }
        Ok(())
    }

    fn spawn_synapse_data_at(
        &self,
        synapse_mapping: &VoxelToVoxelGeneratedSynapseMapping<FIQ>,
    ) -> (SM::SynapseDataInternal, SM::SynapseDataScratch, SM::SynapseDataVariance) {
        let source_layout = self.connectivity_rule_generator.source_layout();
        let destination_layout = self.connectivity_rule_generator.destination_layout();
        // Panics if out of range, which `check_against_rule` prevents
        let internal = self.synapse_internal_data.0[synapse_mapping.synapse_index.quant_to_usize()].clone();
        let scratch = <SM::SynapseScratchGeneration<FIQ> as VoxelToVoxelSynapseScratchGeneration<FIQ, SM>>
            ::generate_synapse_scratch(synapse_mapping, source_layout, destination_layout);
        let variance = <SM::SynapseVarianceGeneration<FIQ> as VoxelToVoxelSynapseVarianceGeneration<FIQ, SM>>
            ::generate_synapse_variance(synapse_mapping, source_layout, destination_layout, &self.axon_bundle_variance);
        (internal, scratch, variance)
    }

    fn into_axon_bundle_data(self) -> (SM::AxonBundleDataProperties, SM::AxonBundleDataInternal, SM::AxonBundleDataScratch, SM::AxonBundleDataVariance) {
        (self.axon_bundle_properties, self.axon_bundle_internal, self.axon_bundle_scratch, self.axon_bundle_variance)
    }

    fn into_storage_or_generator_enum(self) -> VoxelToVoxelSynaptogenesisStorageOrGenerator<FIQ, SM> {
        VoxelToVoxelSynaptogenesisStorageOrGenerator::Storage(self)
    }
}

/// The internal data of every synapse of an axon bundle, in synapse index order
// NOTE: Derives would bound `SM` itself, but only its `SynapseDataInternal` needs the traits
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct VoxelToVoxelSynapseInternalStorage<SM: VoxelToVoxelSynapseModelDefinition>(pub Vec<SM::SynapseDataInternal>);

impl<SM: VoxelToVoxelSynapseModelDefinition> PartialEq for VoxelToVoxelSynapseInternalStorage<SM> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl<SM: VoxelToVoxelSynapseModelDefinition> SynapseModelParameters<SM> for VoxelToVoxelSynapseInternalStorage<SM> {

}


