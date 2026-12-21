use core::marker::PhantomData;
use std::fmt::Debug;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::synaptogenesis::generator::{VoxelToVoxelSynaptogenesisGenerator, VoxelToVoxelSynaptogenesisGeneratorParameters};
#[cfg(feature = "alloc")]
use crate::synapse_models::voxel_to_voxel::synaptogenesis::storage::VoxelToVoxelSynaptogenesisStorage;
#[cfg(feature = "alloc")]
use crate::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesisStorageOrGenerator;
use crate::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;

// TODO we may eventually want to move this to a higher level tag

/// A tag selecting a kind of data held per voxel to voxel synapse model and quantization
pub trait SMV2VDataTag {
    /// The data held for voxel to voxel synapse model `SM`
    type Of<SM: SynapseV2VModelDefinition>;
}

//region Synaptogenesis Tags

/// A SMV2VDataTag that is specific to synaptogenesis
pub trait SynaptogenesisTag<FIQ: FeagiIndexQuantization>: SMV2VDataTag + Clone + Debug
+ Serialize + DeserializeOwned{}

/// Tag selecting the synaptogenesis generator of a voxel to voxel mapping entry
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>(PhantomData<FIQ>);

impl<FIQ: FeagiIndexQuantization> SMV2VDataTag for SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ> {
    type Of<SM: SynapseV2VModelDefinition> = VoxelToVoxelSynaptogenesisGenerator<FIQ, SM>;
}

impl<FIQ: FeagiIndexQuantization> SynaptogenesisTag<FIQ> for SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>{}

/// Tag selecting only the parameters of the synaptogenesis generator of a voxel to voxel mapping
/// entry, without its connectivity rule mapper. These hold what belongs to a brain and what is
/// worked out as well, so a genome file does not store them. Resizing keeps them whole
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SMVoxelToVoxelSynaptogenesisGeneratorParametersTag;

impl SMV2VDataTag for SMVoxelToVoxelSynaptogenesisGeneratorParametersTag {
    type Of<SM: SynapseV2VModelDefinition> = VoxelToVoxelSynaptogenesisGeneratorParameters<SM>;
}

/// Tag selecting only what a genome says about an axon bundle: its properties. This is the form a
/// genome file stores
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SMVoxelToVoxelSynaptogenesisPropertiesTag;

impl SMV2VDataTag for SMVoxelToVoxelSynaptogenesisPropertiesTag {
    type Of<SM: SynapseV2VModelDefinition> = SM::AxonBundleDataProperties;
}

/// Tag selecting the stored synapse data of a voxel to voxel mapping entry
#[cfg(feature = "alloc")]
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SMVoxelToVoxelSynaptogenesisStorageTag<FIQ>(PhantomData<FIQ>);

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> SMV2VDataTag for SMVoxelToVoxelSynaptogenesisStorageTag<FIQ> {
    type Of<SM: SynapseV2VModelDefinition> = VoxelToVoxelSynaptogenesisStorage<FIQ, SM>;
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> SynaptogenesisTag<FIQ> for SMVoxelToVoxelSynaptogenesisStorageTag<FIQ>{}

/// Tag selecting the stored synapse data or the synaptogenesis generator of a voxel to voxel
/// mapping entry
#[cfg(feature = "alloc")]
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>(PhantomData<FIQ>);

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> SMV2VDataTag for SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ> {
    type Of<SM: SynapseV2VModelDefinition> = VoxelToVoxelSynaptogenesisStorageOrGenerator<FIQ, SM>;
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> SynaptogenesisTag<FIQ> for SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>{}

//endregion
