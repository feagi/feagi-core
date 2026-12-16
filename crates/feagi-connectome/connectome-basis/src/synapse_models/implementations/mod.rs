use crate::synapse_models::implementations::voxel_to_voxel::voxel_multiplier::quantizations::{SMVoxelMultiplierQuantEnum, SMVoxelMultiplierQuantKind};
use crate::synapse_models::payload_tag::SMPayloadTag;
pub mod synaptogenesis_generator_voxel_to_voxel;
pub mod voxel_to_voxel;

/// Describes the synapse model, with a nested enum then describing the quantization
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, ::serde::Serialize, ::serde::Deserialize)]
pub enum SMKind {
    VoxelMultiplier(SMVoxelMultiplierQuantKind),
}

/// Data of payload tag `P` for any synapse model, with a nested enum specifying the quantization
#[derive(::serde::Serialize, ::serde::Deserialize)]
#[serde(bound(
    serialize = "SMVoxelMultiplierQuantEnum<P>: ::serde::Serialize",
    deserialize = "SMVoxelMultiplierQuantEnum<P>: ::serde::Deserialize<'de>"
))]
pub enum SMEnum<P: SMPayloadTag> {
    VoxelMultiplier(SMVoxelMultiplierQuantEnum<P>),
}

impl<P: SMPayloadTag> SMEnum<P> {
    /// The synapse model and quantization of the data held
    pub const fn kind(&self) -> SMKind {
        match self {
            Self::VoxelMultiplier(v) => SMKind::VoxelMultiplier(v.quant_kind()),
        }
    }
}

impl<P: SMPayloadTag> Clone for SMEnum<P>
where
    SMVoxelMultiplierQuantEnum<P>: Clone,
{
    fn clone(&self) -> Self {
        match self {
            Self::VoxelMultiplier(v) => Self::VoxelMultiplier(v.clone()),
        }
    }
}

impl<P: SMPayloadTag> core::fmt::Debug for SMEnum<P>
where
    SMVoxelMultiplierQuantEnum<P>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::VoxelMultiplier(v) => f.debug_tuple("VoxelMultiplier").field(v).finish(),
        }
    }
}

// NOTE: No `FlatSynapseModelQuantEnum` yet, as `FlatNeuronModelQuantEnum` is still a stub

/// when going from some enums to others. `K` is the kind enum of the enum being unwrapped, such
/// as the `QuantKind` of a synapse model
#[derive(Debug, thiserror::Error)]
pub enum SynapseModelEnumConversionError<K: core::fmt::Debug> {
    #[error("Unable to unwrap given enum to synapse model and / or quantization! Expected {expected:?}, but the enum holds {actual:?}")]
    IncompatibleUnwrap {
        /// The kind the enum was asked to unwrap to
        expected: K,
        /// The kind the enum actually holds
        actual: K,
    },
    #[error("Unable to unwrap given enum to synapse model! The enum holds a different synapse model")]
    IncompatibleModel,
}
