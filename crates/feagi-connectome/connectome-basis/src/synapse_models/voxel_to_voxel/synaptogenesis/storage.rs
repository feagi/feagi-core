use alloc::vec::Vec;
use serde::{Deserialize, Serialize};
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::synaptogenesis::{VoxelToVoxelSynaptogenesis, VoxelToVoxelSynaptogenesisStorageOrGenerator, VoxelToVoxelSynaptogenesisValidationError};
use crate::synapse_models::voxel_to_voxel::synaptogenesis::generator::{VoxelToVoxelSynaptogenesisGenerator, VoxelToVoxelSynaptogenesisGeneratorParameters};
use crate::synapse_models::voxel_to_voxel::synaptogenesis::synapse_functions::{VoxelToVoxelSynapseScratchGeneration, VoxelToVoxelSynapseVarianceGeneration};
use crate::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapperEnum, VoxelToVoxelGeneratedSynapseMapping};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::synapse_models::voxel_to_voxel::{SynapseV2VModelDefinition, SynapseV2VModelParameter};
use crate::synapse_models::voxel_to_voxel::AxonBundleLocalSynapseCount;

#[derive(Debug)]
pub struct VoxelToVoxelSynaptogenesisStorageParameters<SM: SynapseV2VModelDefinition> {
    pub synapse_internal_data: VoxelToVoxelSynapseInternalStorage<SM>,
    pub axon_bundle_properties: SM::AxonBundleDataProperties,
    pub axon_bundle_internal: SM::AxonBundleDataInternal,
    pub axon_bundle_scratch: SM::AxonBundleDataScratch,
    pub axon_bundle_variance: SM::AxonBundleDataVariance,
}

/// The minimum needed to rebuild a voxel mapping entry directly as it was.
#[derive(Debug)]
pub struct VoxelToVoxelSynaptogenesisStorage<FIQ: FeagiIndexQuantization, SM: SynapseV2VModelDefinition> {
    connectivity_rule_generator: ConnectivityRuleMapperEnum<FIQ>,
    parameters: VoxelToVoxelSynaptogenesisStorageParameters<SM>
}

// NOTE: `check_against_rule` ensures the internal data matches what the rule produces

impl<FIQ: FeagiIndexQuantization, SM: SynapseV2VModelDefinition> VoxelToVoxelSynaptogenesisStorage<FIQ, SM> {
    pub fn new(
        connectivity_rule_generator: ConnectivityRuleMapperEnum<FIQ>,
        parameters: VoxelToVoxelSynaptogenesisStorageParameters<SM>
    ) -> Self {
        Self {
            connectivity_rule_generator,
            parameters
        }
    }

    /// Converts to a generator with the same connectivity rule and axon bundle data. The stored
    /// per synapse data is dropped
    pub fn into_generator(self) -> VoxelToVoxelSynaptogenesisGenerator<FIQ, SM> {
        VoxelToVoxelSynaptogenesisGenerator::new(
            self.connectivity_rule_generator,
            VoxelToVoxelSynaptogenesisGeneratorParameters {
                axon_bundle_properties: self.parameters.axon_bundle_properties,
                axon_bundle_internal: self.parameters.axon_bundle_internal,
                axon_bundle_scratch: self.parameters.axon_bundle_scratch,
                axon_bundle_variance: self.parameters.axon_bundle_variance,
            },
        )
    }
}

impl<FIQ: FeagiIndexQuantization, SM: SynapseV2VModelDefinition>
VoxelToVoxelSynaptogenesis<FIQ, SM> for
VoxelToVoxelSynaptogenesisStorage<FIQ, SM>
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
        // The internal data is stored rather than generated, so it exists unless the model has none
        !<SM::SynapseDataInternal as SynapseV2VModelParameter<SM>>::CAN_SKIP
    }

    fn has_synapse_scratch_data() -> bool {
        <SM::SynapseScratchGeneration<FIQ> as VoxelToVoxelSynapseScratchGeneration<FIQ, SM>>::HAS_SCRATCH
    }

    fn has_synapse_variance_data() -> bool {
        <SM::SynapseVarianceGeneration<FIQ> as VoxelToVoxelSynapseVarianceGeneration<FIQ, SM>>::HAS_VARIANCE
    }

    fn check_against_rule(&self) -> Result<(), VoxelToVoxelSynaptogenesisValidationError> {
        let expected = self.connectivity_rule_generator.number_of_neuron_pairs().quant_to_usize();
        let actual = self.parameters.synapse_internal_data.0.len();
        if expected != actual {
            return Err(VoxelToVoxelSynaptogenesisValidationError::StorageSizeMismatch { expected: expected as u64, actual: actual as u64 });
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
        let internal = self.parameters.synapse_internal_data.0[synapse_mapping.synapse_index.quant_to_usize()].clone();
        let scratch = <SM::SynapseScratchGeneration<FIQ> as VoxelToVoxelSynapseScratchGeneration<FIQ, SM>>
            ::generate_synapse_scratch(synapse_mapping, source_layout, destination_layout);
        let variance = <SM::SynapseVarianceGeneration<FIQ> as VoxelToVoxelSynapseVarianceGeneration<FIQ, SM>>
            ::generate_synapse_variance(synapse_mapping, source_layout, destination_layout, &self.parameters.axon_bundle_variance);
        (internal, scratch, variance)
    }

    fn into_axon_bundle_data(self) -> (SM::AxonBundleDataProperties, SM::AxonBundleDataInternal, SM::AxonBundleDataScratch, SM::AxonBundleDataVariance) {
        (self.parameters.axon_bundle_properties, self.parameters.axon_bundle_internal, self.parameters.axon_bundle_scratch, self.parameters.axon_bundle_variance)
    }

    fn into_storage_or_generator_enum(self) -> VoxelToVoxelSynaptogenesisStorageOrGenerator<FIQ, SM> {
        VoxelToVoxelSynaptogenesisStorageOrGenerator::Storage(self)
    }
}


/// The internal data of every synapse of an axon bundle, in synapse index order. Used 
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct VoxelToVoxelSynapseInternalStorage<SM: SynapseV2VModelDefinition>(pub Vec<SM::SynapseDataInternal>);

impl<SM: SynapseV2VModelDefinition> PartialEq for VoxelToVoxelSynapseInternalStorage<SM> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}


