// TODO implement clone, debug

// TODO Quant Conversions only

/*

/// Data of voxel to voxel payload tag `P` for any voxel to voxel synapse model, with a nested enum
/// specifying the quantization
#[derive(::serde::Serialize, ::serde::Deserialize)]
#[serde(bound(
    serialize = "SMVoxelMultiplierQuantEnum<P>: ::serde::Serialize",
    deserialize = "SMVoxelMultiplierQuantEnum<P>: ::serde::Deserialize<'de>"
))]
pub enum SMVoxelToVoxelEnum<P: SMVoxelToVoxelPayloadTag> {
    VoxelMultiplier(SMVoxelMultiplierQuantEnum<P>),
}

impl<P: SMVoxelToVoxelPayloadTag> SMVoxelToVoxelEnum<P> {
    /// The synapse model and quantization of the data held
    pub const fn kind(&self) -> SMKind {
        match self {
            Self::VoxelMultiplier(v) => SMKind::VoxelMultiplier(v.quant_kind()),
        }
    }
}

impl<P: SMVoxelToVoxelPayloadTag> Clone for SMVoxelToVoxelEnum<P>
where
    SMVoxelMultiplierQuantEnum<P>: Clone,
{
    fn clone(&self) -> Self {
        match self {
            Self::VoxelMultiplier(v) => Self::VoxelMultiplier(v.clone()),
        }
    }
}

impl<P: SMVoxelToVoxelPayloadTag> core::fmt::Debug for SMVoxelToVoxelEnum<P>
where
    SMVoxelMultiplierQuantEnum<P>: core::fmt::Debug,
{
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::VoxelMultiplier(v) => f.debug_tuple("VoxelMultiplier").field(v).finish(),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<SMVoxelToVoxelEnum<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>> for SMVoxelToVoxelEnum<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>> {
    fn from(value: SMVoxelToVoxelEnum<SMVoxelToVoxelSynaptogenesisGeneratorTag<FIQ>>) -> Self {
        match value {
            SMVoxelToVoxelEnum::VoxelMultiplier(q) => Self::VoxelMultiplier(q.into()),
        }
    }
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> From<SMVoxelToVoxelEnum<SMVoxelToVoxelSynaptogenesisStorageTag<FIQ>>> for SMVoxelToVoxelEnum<SMVoxelToVoxelSynaptogenesisStorageOrGeneratorTag<FIQ>> {
    fn from(value: SMVoxelToVoxelEnum<SMVoxelToVoxelSynaptogenesisStorageTag<FIQ>>) -> Self {
        match value {
            SMVoxelToVoxelEnum::VoxelMultiplier(q) => Self::VoxelMultiplier(q.into()),
        }
    }
}


 */