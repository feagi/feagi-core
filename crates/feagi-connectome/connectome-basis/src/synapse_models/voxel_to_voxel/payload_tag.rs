use core::marker::PhantomData;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::payload_tag::SMPayloadTag;
use crate::synapse_models::voxel_to_voxel::synaptogenesis::generator::VoxelToVoxelSynaptogenesisGenerator;
#[cfg(feature = "alloc")]
use crate::synapse_models::voxel_to_voxel::synaptogenesis::storage::VoxelToVoxelSynaptogenesisStorage;
#[cfg(feature = "alloc")]
use crate::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesisStorageOrGenerator;
use crate::synapse_models::voxel_to_voxel::VoxelToVoxelSynapseModelDefinition;

/// A tag selecting a kind of data held per voxel to voxel synapse model and quantization
pub trait SMVoxelToVoxelPayloadTag {
    /// The data held for voxel to voxel synapse model `SM`
    type Of<SM: VoxelToVoxelSynapseModelDefinition>;
}

// NOTE: Every tag valid for all synapse models is valid for voxel to voxel ones, which lets
// `SMEnum` hold the quant enums of voxel to voxel models
impl<P: SMPayloadTag> SMVoxelToVoxelPayloadTag for P {
    type Of<SM: VoxelToVoxelSynapseModelDefinition> = <P as SMPayloadTag>::Of<SM>;
}

/// Tag selecting the synaptogenesis generator of a voxel to voxel mapping entry
pub struct SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>(PhantomData<FIQ>);

impl<FIQ: FeagiIndexQuantization> SMVoxelToVoxelPayloadTag for SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ> {
    type Of<SM: VoxelToVoxelSynapseModelDefinition> = VoxelToVoxelSynaptogenesisGenerator<FIQ, SM>;
}

/// Tag selecting the stored synapse data of a voxel to voxel mapping entry
#[cfg(feature = "alloc")]
pub struct SMVoxelToVoxelSynaptogenesisStorageTag<FIQ>(PhantomData<FIQ>);

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> SMVoxelToVoxelPayloadTag for SMVoxelToVoxelSynaptogenesisStorageTag<FIQ> {
    type Of<SM: VoxelToVoxelSynapseModelDefinition> = VoxelToVoxelSynaptogenesisStorage<FIQ, SM>;
}

/// Tag selecting the stored synapse data or the synaptogenesis generator of a voxel to voxel
/// mapping entry
#[cfg(feature = "alloc")]
pub struct SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>(PhantomData<FIQ>);

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> SMVoxelToVoxelPayloadTag for SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ> {
    type Of<SM: VoxelToVoxelSynapseModelDefinition> = VoxelToVoxelSynaptogenesisStorageOrGenerator<FIQ, SM>;
}
