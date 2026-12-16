use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::synaptogenesis::generator::VoxelToVoxelSynaptogenesisGenerator;
use crate::synapse_models::voxel_to_voxel::synaptogenesis::storage::VoxelToVoxelSynaptogenesisStorage;
use crate::synapse_models::voxel_to_voxel::VoxelToVoxelSynapseModelDefinition;
use crate::synapse_models::wrapped_indexing::AxonBundleLocalSynapseCount;

pub mod generator;
pub mod storage;
pub mod synapse_functions;

pub trait VoxelToVoxelSynaptogenesis<FIQ, SM>
where
    FIQ: FeagiIndexQuantization,
    SM: VoxelToVoxelSynapseModelDefinition,
{
    fn get_number_synapses_to_allocate(&self) -> AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>;
    fn axon_bundle_properties(&self) -> &SM::AxonBundleDataProperties;
    fn axon_bundle_internal(&self) -> &SM::AxonBundleDataInternal;
    fn axon_bundle_scratch(&self) -> &SM::AxonBundleDataScratch;
    fn axon_bundle_variance(&self) -> &SM::AxonBundleDataVariance;
    fn has_synapse_internal_data() -> bool;
    fn has_synapse_scratch_data() -> bool;
    fn has_synapse_variance_data() -> bool;
    fn into_storage_or_generator_enum(self) -> VoxelToVoxelSynaptogenesisStorageOrGenerator<FIQ, SM>;
}

pub enum VoxelToVoxelSynaptogenesisStorageOrGenerator<FIQ, SM>
where
    FIQ: FeagiIndexQuantization,
    SM: VoxelToVoxelSynapseModelDefinition,
{
    Generator(VoxelToVoxelSynaptogenesisGenerator<FIQ, SM, SM::SynapseInternalGeneration<FIQ>>),
    Storage(VoxelToVoxelSynaptogenesisStorage<FIQ, SM>)
}

impl<FIQ, SM> VoxelToVoxelSynaptogenesis<FIQ, SM> for VoxelToVoxelSynaptogenesisStorageOrGenerator<FIQ, SM>
where
    FIQ: FeagiIndexQuantization,
    SM: VoxelToVoxelSynapseModelDefinition,
{
    fn get_number_synapses_to_allocate(&self) -> AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant> {
        todo!()
    }

    fn axon_bundle_properties(&self) -> &SM::AxonBundleDataProperties {
        todo!()
    }

    fn axon_bundle_internal(&self) -> &SM::AxonBundleDataInternal {
        todo!()
    }

    fn axon_bundle_scratch(&self) -> &SM::AxonBundleDataScratch {
        todo!()
    }

    fn axon_bundle_variance(&self) -> &SM::AxonBundleDataVariance {
        todo!()
    }

    fn has_synapse_internal_data() -> bool {
        todo!()
    }

    fn has_synapse_scratch_data() -> bool {
        todo!()
    }

    fn has_synapse_variance_data() -> bool {
        todo!()
    }

    fn into_storage_or_generator_enum(self) -> VoxelToVoxelSynaptogenesisStorageOrGenerator<FIQ, SM> {
        todo!()
    }
}



