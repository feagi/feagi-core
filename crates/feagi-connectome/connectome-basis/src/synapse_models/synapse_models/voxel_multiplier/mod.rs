//! The `VoxelMultiplier` synapse model: a voxel to voxel model whose axon bundles scale what
//! passes through them by a single multiplier

pub mod data;
pub mod quantizations;
pub mod synaptogenesis;

pub use data::*;
use crate::neuron_layout::voxel::NeuronLayoutTagVoxel;
use crate::synapse_models::synapse_basis::SynapseModel;
use crate::synapse_models::synapse_models::voxel_multiplier::quantizations::SMVoxelMultiplierQuantKind;

/// Quantization For the Voxel Multiplier type
// NOTE: The supertraits past the model are what `NeuronModel` gets through
// `MembranePotentialQuantization`, needed for the data structs to derive their traits
pub trait SMVoxelMultiplierTrait: Copy + PartialEq + Send + Sync + ::serde::Serialize + ::serde::de::DeserializeOwned + 'static
+ SynapseModel<
    SourceAreaLayoutTagRestriction=NeuronLayoutTagVoxel,
    DestinationAreaLayoutTagRestriction=NeuronLayoutTagVoxel,
    AxonBundleDataProperties=SMVoxelMultiplierDataAxonBundleProperties<Self>,
    AxonBundleDataInternal=SMVoxelMultiplierDataAxonBundleInternal<Self>,
    AxonBundleDataScratch=SMVoxelMultiplierDataAxonBundleScratch<Self>,
    SynapseDataInternal=SMVoxelMultiplierDataSynapseInternal<Self>,
    SynapseDataScratch=SMVoxelMultiplierDataSynapseScratch<Self>,
    QuantKind = SMVoxelMultiplierQuantKind,
>
{
    #[doc = " For scaling what passes through the axon bundle"]
    type Multiplier: ::feagi_basis::quantization::quantizable::QuantizedDecimalUnwrappedTrait;
}
