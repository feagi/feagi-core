
pub mod generator;
// Stored synapse data is heap allocated
#[cfg(feature = "alloc")]
pub mod storage;
pub mod synapse_functions;

use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::{VoxelToVoxelSynaptogenesisGenerator, VoxelToVoxelSynaptogenesisGeneratorParameters};
#[cfg(feature = "alloc")]
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::storage::VoxelToVoxelSynaptogenesisStorage;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapperEnum, VoxelToVoxelGeneratedSynapseMapping};
use crate::connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::AxonBundleLocalSynapseCount;

/// System to generate synapses for Voxel to Voxel mappings
pub trait VoxelToVoxelSynaptogenesis<FIQ, SM>
where
    FIQ: FeagiIndexQuantization,
    SM: SynapseV2VModelDefinition,
{
    fn get_number_synapses_to_allocate(&self) -> AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>;
    /// The rule that decides which neuron pairs get a synapse. Iterating it gives every synapse to
    /// spawn, in synapse index order
    fn connectivity_rule(&self) -> &ConnectivityRuleMapperEnum<FIQ>;
    fn axon_bundle_properties(&self) -> &SM::AxonBundleDataProperties;
    fn axon_bundle_internal(&self) -> &SM::AxonBundleDataInternal;
    fn axon_bundle_scratch(&self) -> &SM::AxonBundleDataScratch;
    fn axon_bundle_variance(&self) -> &SM::AxonBundleDataVariance;
    fn has_synapse_internal_data() -> bool;
    fn has_synapse_scratch_data() -> bool;
    fn has_synapse_variance_data() -> bool;

    /// Structural checks run before any synapse is spawned. Accepts everything by default
    fn check_against_rule(&self) -> Result<(), VoxelToVoxelSynaptogenesisValidationError> {
        Ok(())
    }

    /// The data of the synapse at `synapse_mapping`, which must come from iterating
    /// `connectivity_rule`
    fn spawn_synapse_data_at(
        &self,
        synapse_mapping: &VoxelToVoxelGeneratedSynapseMapping<FIQ>,
    ) -> (SM::SynapseDataInternal, SM::SynapseDataScratch, SM::SynapseDataVariance);

    /// Copies this as a generator with the same connectivity rule and axon bundle data. Any stored per
    /// synapse data is left out
    fn copy_as_generator(&self) -> VoxelToVoxelSynaptogenesisGenerator<FIQ, SM> {
        VoxelToVoxelSynaptogenesisGenerator::new(
            self.connectivity_rule().clone(),
            VoxelToVoxelSynaptogenesisGeneratorParameters {
                axon_bundle_properties: self.axon_bundle_properties().clone(),
                axon_bundle_internal: self.axon_bundle_internal().clone(),
                axon_bundle_scratch: self.axon_bundle_scratch().clone(),
                axon_bundle_variance: self.axon_bundle_variance().clone(),
            },
        )
    }

    /// Consumes this into its axon bundle level data
    fn into_axon_bundle_data(self) -> (SM::AxonBundleDataProperties, SM::AxonBundleDataInternal, SM::AxonBundleDataScratch, SM::AxonBundleDataVariance);

    #[cfg(feature = "alloc")]
    fn into_storage_or_generator_enum(self) -> VoxelToVoxelSynaptogenesisStorageOrGenerator<FIQ, SM>;
}

#[cfg(feature = "alloc")]
#[derive(Debug)]
pub enum VoxelToVoxelSynaptogenesisStorageOrGenerator<FIQ, SM>
where
    FIQ: FeagiIndexQuantization,
    SM: SynapseV2VModelDefinition,
{
    Generator(VoxelToVoxelSynaptogenesisGenerator<FIQ, SM>),
    Storage(VoxelToVoxelSynaptogenesisStorage<FIQ, SM>)
}

#[cfg(feature = "alloc")]
impl<FIQ, SM> VoxelToVoxelSynaptogenesisStorageOrGenerator<FIQ, SM>
where
    FIQ: FeagiIndexQuantization,
    SM: SynapseV2VModelDefinition,
{
    /// Converts to a generator. Any stored per synapse data is dropped
    pub fn into_generator(self) -> VoxelToVoxelSynaptogenesisGenerator<FIQ, SM> {
        match self {
            Self::Generator(generator) => generator,
            Self::Storage(storage) => storage.into_generator(),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ, SM> VoxelToVoxelSynaptogenesis<FIQ, SM> for VoxelToVoxelSynaptogenesisStorageOrGenerator<FIQ, SM>
where
    FIQ: FeagiIndexQuantization,
    SM: SynapseV2VModelDefinition,
{
    fn get_number_synapses_to_allocate(&self) -> AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant> {
        match self {
            Self::Generator(generator) => generator.get_number_synapses_to_allocate(),
            Self::Storage(storage) => storage.get_number_synapses_to_allocate(),
        }
    }

    fn connectivity_rule(&self) -> &ConnectivityRuleMapperEnum<FIQ> {
        match self {
            Self::Generator(generator) => generator.connectivity_rule(),
            Self::Storage(storage) => storage.connectivity_rule(),
        }
    }

    fn axon_bundle_properties(&self) -> &SM::AxonBundleDataProperties {
        match self {
            Self::Generator(generator) => generator.axon_bundle_properties(),
            Self::Storage(storage) => storage.axon_bundle_properties(),
        }
    }

    fn axon_bundle_internal(&self) -> &SM::AxonBundleDataInternal {
        match self {
            Self::Generator(generator) => generator.axon_bundle_internal(),
            Self::Storage(storage) => storage.axon_bundle_internal(),
        }
    }

    fn axon_bundle_scratch(&self) -> &SM::AxonBundleDataScratch {
        match self {
            Self::Generator(generator) => generator.axon_bundle_scratch(),
            Self::Storage(storage) => storage.axon_bundle_scratch(),
        }
    }

    fn axon_bundle_variance(&self) -> &SM::AxonBundleDataVariance {
        match self {
            Self::Generator(generator) => generator.axon_bundle_variance(),
            Self::Storage(storage) => storage.axon_bundle_variance(),
        }
    }

    // NOTE: The variant is not known without self, so these are true if either variant may have
    // the data

    fn has_synapse_internal_data() -> bool {
        VoxelToVoxelSynaptogenesisGenerator::<FIQ, SM>::has_synapse_internal_data()
            || VoxelToVoxelSynaptogenesisStorage::<FIQ, SM>::has_synapse_internal_data()
    }

    fn has_synapse_scratch_data() -> bool {
        VoxelToVoxelSynaptogenesisGenerator::<FIQ, SM>::has_synapse_scratch_data()
            || VoxelToVoxelSynaptogenesisStorage::<FIQ, SM>::has_synapse_scratch_data()
    }

    fn has_synapse_variance_data() -> bool {
        VoxelToVoxelSynaptogenesisGenerator::<FIQ, SM>::has_synapse_variance_data()
            || VoxelToVoxelSynaptogenesisStorage::<FIQ, SM>::has_synapse_variance_data()
    }

    fn check_against_rule(&self) -> Result<(), VoxelToVoxelSynaptogenesisValidationError> {
        match self {
            Self::Generator(generator) => generator.check_against_rule(),
            Self::Storage(storage) => storage.check_against_rule(),
        }
    }

    fn spawn_synapse_data_at(
        &self,
        synapse_mapping: &VoxelToVoxelGeneratedSynapseMapping<FIQ>,
    ) -> (SM::SynapseDataInternal, SM::SynapseDataScratch, SM::SynapseDataVariance) {
        match self {
            Self::Generator(generator) => generator.spawn_synapse_data_at(synapse_mapping),
            Self::Storage(storage) => storage.spawn_synapse_data_at(synapse_mapping),
        }
    }

    fn into_axon_bundle_data(self) -> (SM::AxonBundleDataProperties, SM::AxonBundleDataInternal, SM::AxonBundleDataScratch, SM::AxonBundleDataVariance) {
        match self {
            Self::Generator(generator) => generator.into_axon_bundle_data(),
            Self::Storage(storage) => storage.into_axon_bundle_data(),
        }
    }

    fn into_storage_or_generator_enum(self) -> VoxelToVoxelSynaptogenesisStorageOrGenerator<FIQ, SM> {
        self
    }
}

#[derive(Debug, thiserror::Error, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VoxelToVoxelSynaptogenesisValidationError {
    #[error("The stored synapse data holds {actual} synapses, but the connectivity rule produces {expected}!")]
    StorageSizeMismatch {
        /// Number of synapses the connectivity rule produces
        expected: u64,
        /// Number of synapses the stored data holds
        actual: u64,
    },
}
