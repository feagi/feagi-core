use crate::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::connectivity_rules::{
    block_synapses, checked_pair_count, voxel_size_and_density, ConnectedBlock, ConnectivityRuleMapper, ConnectivityRuleMapperEnum,
    ConnectivityRuleMapperInitError, VoxelToVoxelGeneratedSynapseMapping,
};
use crate::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, SynapseCount};
use core::ops::Range;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

/// The axis (0 to 2 for X to Z) of the other area that each axis is paired with. Works in both directions, as at
/// most 2 axes are swapped
const OTHER_AXIS: [usize; 3] = [0, 1, 2];

/// Connectivity Generator (Voxel to Voxel) that scales the source area onto the destination area,
/// each axis on its own. Several source voxels share a destination voxel along an axis that gets
/// smaller, and a source voxel connects to several along one that gets larger. No User Parameters
#[derive(Debug, Clone)]
pub struct ConnectivityRuleMapperProjector<FIQ: FeagiIndexQuantization> {
    source_layout: NeuronLayoutVoxel<FIQ>,
    destination_layout: NeuronLayoutVoxel<FIQ>,
    number_pairs: AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperProjector<FIQ> {
    /// Validates that the number of neuron pairs fits the synapse index quantization
    fn new(source_layout: NeuronLayoutVoxel<FIQ>, destination_layout: NeuronLayoutVoxel<FIQ>) -> Result<Self, ConnectivityRuleMapperInitError> {
        let number_pairs = scaled_pair_count(&source_layout, &destination_layout, OTHER_AXIS)?;

        Ok(Self { source_layout, destination_layout, number_pairs })
    }
}

impl<FIQ: FeagiIndexQuantization> From<ConnectivityRuleMapperProjector<FIQ>> for ConnectivityRuleMapperEnum<FIQ> {
    fn from(value: ConnectivityRuleMapperProjector<FIQ>) -> Self {
        ConnectivityRuleMapperEnum::Projector(value)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapper<FIQ> for ConnectivityRuleMapperProjector<FIQ> {
    type InitParameters = ();

    fn init_generator(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        _parameters: Self::InitParameters,
    ) -> Result<Self, ConnectivityRuleMapperInitError> {
        Self::new(source_layout, destination_layout)
    }

    fn source_layout(&self) -> &NeuronLayoutVoxel<FIQ> {
        &self.source_layout
    }

    fn destination_layout(&self) -> &NeuronLayoutVoxel<FIQ> {
        &self.destination_layout
    }

    fn number_of_neuron_pairs(&self) -> AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant> {
        self.number_pairs
    }

    fn number_skipped_synapses(&self) -> SynapseCount<FIQ::SynapseIndexCountQuant> {
        // None are ever skipped, as it names no voxels that could be outside an area
        SynapseCount::QUANT_ZERO
    }

    fn into_enum(self) -> ConnectivityRuleMapperEnum<FIQ> {
        ConnectivityRuleMapperEnum::Projector(self)
    }

    fn iter(&self) -> impl ExactSizeIterator<Item = VoxelToVoxelGeneratedSynapseMapping<FIQ>> {
        let blocks = scaled_blocks(&self.source_layout, &self.destination_layout, OTHER_AXIS);
        block_synapses(&self.source_layout, &self.destination_layout, self.number_pairs, blocks)
    }
}

//region Shared with the transposes

/// How many neuron pairs are connected, if that fits the synapse index quantization. `other_axis` says which
/// axis of the other area each axis is paired with
pub(super) fn scaled_pair_count<FIQ: FeagiIndexQuantization>(
    source_layout: &NeuronLayoutVoxel<FIQ>,
    destination_layout: &NeuronLayoutVoxel<FIQ>,
    other_axis: [usize; 3],
) -> Result<AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>, ConnectivityRuleMapperInitError> {
    let (source_size, source_density) = voxel_size_and_density(source_layout);
    let (destination_size, destination_density) = voxel_size_and_density(destination_layout);
    // The axes are independent, so the counts per axis can be multiplied
    let [x, y, z] = [0, 1, 2].map(|axis| number_connected_positions(source_size[axis], destination_size[other_axis[axis]]));
    // Every neuron of a source voxel connects to every neuron of its destination voxels
    checked_pair_count::<FIQ>(&[x, y, z, source_density, destination_density])
}

/// One block per source voxel, so nothing can be connected twice
pub(super) fn scaled_blocks<FIQ: FeagiIndexQuantization>(
    source_layout: &NeuronLayoutVoxel<FIQ>,
    destination_layout: &NeuronLayoutVoxel<FIQ>,
    other_axis: [usize; 3],
) -> impl Iterator<Item = ConnectedBlock> + use<FIQ> {
    let ([source_x, source_y, source_z], _) = voxel_size_and_density(source_layout);
    let (destination_size, _) = voxel_size_and_density(destination_layout);
    let [to_x, to_y, to_z] = other_axis;

    (0..source_z).flat_map(move |z| {
        let range_z = scaled_positions(z, source_z, destination_size[to_z]);
        (0..source_y).flat_map(move |y| {
            let range_y = scaled_positions(y, source_y, destination_size[to_y]);
            let range_z = range_z.clone();
            (0..source_x).map(move |x| {
                let range_x = scaled_positions(x, source_x, destination_size[to_x]);
                // Swapping 2 axes is its own opposite, so this is also where each destination axis comes from
                let from = [&range_x, &range_y, &range_z];
                ConnectedBlock { source: [x, y, z], destination: [to_x, to_y, to_z].map(|axis| from[axis].clone()) }
            })
        })
    })
}

//endregion

//region Internal

/// The positions on a destination axis that a position on a source axis is scaled to. None if the
/// destination has no positions.
///
/// Every position of the longer one of the two axes belongs to exactly one of the shorter one: its
/// position times the shorter length, divided by the longer one, rounded down. In whole numbers, so that
/// it is the same on every platform, and no position can be lost to rounding
fn scaled_positions(source_position: usize, source_length: usize, destination_length: usize) -> Range<usize> {
    if destination_length == 0 {
        0..0
    } else if source_length >= destination_length {
        let (position, _) = multiply_then_divide(source_position, destination_length, source_length);
        position..position + 1
    } else {
        // All that belong to the source position, from the first that does to the first that belongs to the
        // next one
        let first_of = |position: usize| {
            let (first, remainder) = multiply_then_divide(position, destination_length, source_length);
            if remainder { first + 1 } else { first }
        };
        first_of(source_position)..first_of(source_position + 1)
    }
}

/// How many pairs of positions [`scaled_positions`] gives for a whole axis: one for every position of the
/// longer axis
fn number_connected_positions(source_length: usize, destination_length: usize) -> usize {
    if source_length == 0 || destination_length == 0 { 0 } else { source_length.max(destination_length) }
}

/// `value * factor / divisor` rounded down, and if there was a remainder. The result MUST fit a usize.
/// Only uses numbers wider than that if the product needs it, as those are slow to divide on small chips
fn multiply_then_divide(value: usize, factor: usize, divisor: usize) -> (usize, bool) {
    match value.checked_mul(factor) {
        Some(product) => (product / divisor, product % divisor != 0),
        None => {
            let (product, divisor) = (value as u128 * factor as u128, divisor as u128);
            ((product / divisor) as usize, product % divisor != 0)
        }
    }
}

//endregion

/// Lengths whose product does not fit a usize, which no area in a test can have. The rest is tested through
/// the rule
#[cfg(all(test, target_pointer_width = "64"))]
mod tests {
    use super::*;

    #[test]
    fn huge_axes_are_scaled_exactly() {
        let (longer, shorter) = (1usize << 40, (1usize << 40) - 3);
        assert!(longer.checked_mul(shorter).is_none(), "the product fits, so this tests nothing new");
        for position in [0, 1, 1 << 39, shorter - 1] {
            let exact = (position as u128 * shorter as u128 / longer as u128) as usize;
            assert_eq!(scaled_positions(position, longer, shorter), exact..exact + 1);
            // The other way round, each position has those that belong to it, and no other
            let connected = scaled_positions(position, shorter, longer);
            let belongs_to = |other: usize| (other as u128 * shorter as u128 / longer as u128) as usize;
            assert!(connected.clone().all(|other| belongs_to(other) == position) && !connected.is_empty(), "{position}: {connected:?}");
            assert!(connected.start == 0 || belongs_to(connected.start - 1) < position);
            assert!(connected.end == longer || belongs_to(connected.end) > position);
        }
    }
}
