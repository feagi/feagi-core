//! Not Necessarily stored in the connectome, but used during reshaping functions
//! Stored in this crate as Connectivity Rules from genome needs to be able to init this, and the
//! burst engines need to be able to interpret this (assuming alloc)

pub mod voxel_to_voxel;

use crate::connectivity_generator::voxel_to_voxel::all_to_all::ConnectivityGeneratorVoxelAllToAll;
use crate::connectivity_generator::voxel_to_voxel::all_to_voxel::ConnectivityGeneratorAllToVoxel;
use crate::connectivity_generator::voxel_to_voxel::single_voxel::ConnectivityGeneratorSingleVoxel;
use crate::connectivity_generator::voxel_to_voxel::vector::ConnectivityGeneratorVoxelVector;
use crate::connectivity_generator::voxel_to_voxel::voxel_to_all::ConnectivityGeneratorVoxelToAll;
use crate::neuron_layout::NeuronLayoutParameters;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::synapse_basis::wrapped_indexing::AxonBundleLocalSynapseCount;
use core::fmt::Debug;
use feagi_basis::neurons::CorticalAreaNeuronLocalIndex;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

/// Used to create or remove connections
pub trait ConnectivityGenerator<FIQ: FeagiIndexQuantization>:
Clone + Debug + Into<ConnectivityGeneratorEnum<FIQ>> + Send {
    type MappingInputLayout: NeuronLayoutParameters<FIQ>;
    type MappingOutputLayout: NeuronLayoutParameters<FIQ>;
}

pub type LocalNeuronIndexPair<FIQ: FeagiIndexQuantization> = (
    CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
    CorticalAreaNeuronLocalIndex<FIQ::NeuronIndexCountQuant>,
);

#[derive(Clone, Debug)]
pub enum ConnectivityGeneratorEnum<FIQ: FeagiIndexQuantization> {
    AllToAll(ConnectivityGeneratorVoxelAllToAll<FIQ>),
    AllToVoxel(ConnectivityGeneratorAllToVoxel<FIQ>),
    SingleVoxel(ConnectivityGeneratorSingleVoxel<FIQ>),
    VoxelToAll(ConnectivityGeneratorVoxelToAll<FIQ>),
    Vector(ConnectivityGeneratorVoxelVector<FIQ>)
}

/// Why a connectivity generator could not be constructed for the given layouts
#[derive(Debug, thiserror::Error, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConnectivityGeneratorInitError {
    #[error("Number of synapses to generate exceeds the synapse index quantization")]
    TooManySynapses,
}

//region Internal

/// Multiplies the given factors into the number of neuron pairs a generator will create, failing
/// if the result does not fit the synapse index quantization
fn checked_pair_count<FIQ: FeagiIndexQuantization>(
    factors: &[usize],
) -> Result<AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>, ConnectivityGeneratorInitError> {
    let total_pairs = factors.iter()
        .try_fold(1usize, |total, factor| total.checked_mul(*factor))
        .ok_or(ConnectivityGeneratorInitError::TooManySynapses)?;
    AxonBundleLocalSynapseCount::quant_try_from_usize(total_pairs)
        .map_err(|_| ConnectivityGeneratorInitError::TooManySynapses)
}

//endregion