#[cfg(feature = "alloc")]
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};
#[cfg(feature = "alloc")]
use crate::basis::collections::bit_packed_bool::par_data::BitBatchParDataVector;
use crate::basis::create_wrapped_quantized_unsigned_integer;
#[cfg(feature = "alloc")]
use crate::basis::parallelism::feagi_channel::recycling::Recyclable;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantization;

pub const VISUALIZATION_VERSION: u8 = 0;

/// How many bytes of a visualization packet come before the bit data
pub const VISUALIZATION_PACKET_HEADER_LEN: u8 = 3;

/// Backed by a heap allocated `BitBatchParDataVector`, so requires alloc
#[cfg(feature = "alloc")]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BurstVisualizationData<FIQ: FeagiIndexQuantization> {
    pub version: u8,
    pub change_counter: VisualizationStructureChangeCounter,
    pub bit_data: BitBatchParDataVector<
        NeuronVisualizationVoxelByteIndex<FIQ::NeuronIndexCountQuant>,
        NeuronVisualizationVoxelBitIndex<FIQ::NeuronIndexCountQuant>,
        VoxelBitPacked
    >
}

#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> BurstVisualizationData<FIQ> {
    pub fn new() -> Self {
        Self {
            version: VISUALIZATION_VERSION,
            change_counter: VisualizationStructureChangeCounter(0),
            bit_data: BitBatchParDataVector::new_uniform(Default::default(),0),
        }
    }

    /// How this is sent to viewers: the version (1 byte), the change counter (2 bytes, little endian),
    /// then the bit data as is
    pub fn to_packet(&self) -> Vec<u8> {
        let bits = self.bit_data.store();
        let mut packet = Vec::with_capacity(usize::from(VISUALIZATION_PACKET_HEADER_LEN) + bits.len());
        packet.push(self.version);
        packet.extend_from_slice(&self.change_counter.0.to_le_bytes());
        packet.extend_from_slice(bits);
        packet
    }
}

/// Each channel slot keeps its allocation between bursts. Every burst sending visualization
/// overwrites it, so nothing is cleared on recycling
#[cfg(feature = "alloc")]
impl<FIQ: FeagiIndexQuantization> Recyclable for BurstVisualizationData<FIQ> {
    fn new_for_recycler() -> Self {
        Self::new()
    }
}

/// Differs whenever where cortical areas are in the visualization does. Wraps around, so it can only be
/// checked for equality
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VisualizationStructureChangeCounter(pub u16);

/// Provides context for a cortical area to understand how to read visualization data
pub enum CorticalAreaVisualizationContext<FIQ: FeagiIndexQuantization> {
    /// Voxel data, cortical area starts reading at this byte
    DimensionalVoxelIndex(NeuronVisualizationVoxelByteIndex<FIQ::NeuronIndexCountQuant>)
    // TODO memory
}


pub type VoxelBitPacked = u8;

create_wrapped_quantized_unsigned_integer!(
    /// Represents the index of the byte index on the neuron visualization array
    pub NeuronVisualizationVoxelByteIndex
);

create_wrapped_quantized_unsigned_integer!(
    /// Represents the index of the bit index on the neuron visualization array
    pub NeuronVisualizationVoxelBitIndex
);