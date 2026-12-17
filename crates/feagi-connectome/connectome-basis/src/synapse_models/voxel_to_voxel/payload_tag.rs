use core::marker::PhantomData;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::synaptogenesis::generator::VoxelToVoxelSynaptogenesisGenerator;
#[cfg(feature = "alloc")]
use crate::synapse_models::voxel_to_voxel::synaptogenesis::storage::VoxelToVoxelSynaptogenesisStorage;
#[cfg(feature = "alloc")]
use crate::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesisStorageOrGenerator;
use crate::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;

// TODO we may eventually want to move this to a higher level tag

/// A tag selecting a kind of data held per voxel to voxel synapse model and quantization
pub trait SMV2VPayloadTag {
    /// The data held for voxel to voxel synapse model `SM`
    type Of<SM: SynapseV2VModelDefinition>;
}

/// Tag selecting the synaptogenesis generator of a voxel to voxel mapping entry
pub struct SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>(PhantomData<FIQ>);

impl<FIQ: FeagiIndexQuantization> SMV2VPayloadTag for SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ> {
    type Of<SM: SynapseV2VModelDefinition> = VoxelToVoxelSynaptogenesisGenerator<FIQ, SM>;
}

/// Tag selecting the stored synapse data of a voxel to voxel mapping entry
#[cfg(feature = "alloc")]
pub struct SMVoxelToVoxelSynaptogenesisStorageTag<FIQ>(PhantomData<FIQ>);

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> SMV2VPayloadTag for SMVoxelToVoxelSynaptogenesisStorageTag<FIQ> {
    type Of<SM: SynapseV2VModelDefinition> = VoxelToVoxelSynaptogenesisStorage<FIQ, SM>;
}

/// Tag selecting the stored synapse data or the synaptogenesis generator of a voxel to voxel
/// mapping entry
#[cfg(feature = "alloc")]
pub struct SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>(PhantomData<FIQ>);

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> SMV2VPayloadTag for SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ> {
    type Of<SM: SynapseV2VModelDefinition> = VoxelToVoxelSynaptogenesisStorageOrGenerator<FIQ, SM>;
}
