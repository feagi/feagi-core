//! The `VoxelMultiplier` synapse model: a voxel to voxel model whose axon bundles scale what
//! passes through them by a single multiplier

pub mod data;
pub mod quantizations;


pub use data::*;
use crate::synapse_models::implementations::voxel_to_voxel::voxel_multiplier::quantizations::SMVoxelMultiplierQuantKind;
use crate::synapse_models::voxel_to_voxel::VoxelToVoxelSynapseModelDefinition;

/// Quantization For the Voxel Multiplier type
// NOTE: The supertraits past the model are what `NeuronModel` gets through
// `MembranePotentialQuantization`, needed for the data structs to derive their traits
pub trait SMVoxelMultiplierTrait: Copy + PartialEq + Send + Sync + ::serde::Serialize + ::serde::de::DeserializeOwned + 'static
+ VoxelToVoxelSynapseModelDefinition<
    AxonBundleDataProperties=SMVoxelMultiplierDataAxonBundleProperties<Self>,
    AxonBundleDataInternal=(),
    AxonBundleDataScratch=(),
    SynapseDataInternal=(),
    SynapseDataScratch=(),
    QuantKind = SMVoxelMultiplierQuantKind,
>
{
    #[doc = " For scaling what passes through the axon bundle"]
    type Multiplier: ::feagi_basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait;
}
