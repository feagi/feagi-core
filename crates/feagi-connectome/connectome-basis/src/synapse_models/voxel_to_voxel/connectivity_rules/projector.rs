use crate::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::connectivity_rules::{
    block_synapses, checked_pair_count, voxel_size_and_density, ConnectedBlock, ConnectivityRuleMapper, ConnectivityRuleMapperEnum,
    ConnectivityRuleMapperInitError, ConnectivityRuleMapperInitParameters, VoxelToVoxelGeneratedSynapseMapping,
};
use crate::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, SynapseCount};
use core::ops::Range;
use serde::{Deserialize, Serialize};

/// Which axis of the source area each axis of the destination area is scaled from.
///
/// Saved by position in this list, so only ever append to it!
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProjectorAxes {
    /// Each from the same axis
    Straight,
    SwappedXY,
    SwappedYZ,
    SwappedXZ,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperInitParameters<FIQ> for ProjectorAxes {
    const IS_INNATE: bool = true;
}

/// Connectivity Generator (Voxel to Voxel) that scales the source area onto the destination area,
/// each axis on its own. Several source voxels share a destination voxel along an axis that gets
/// smaller, and a source voxel connects to several along one that gets larger. No User Parameters
#[derive(Debug, Clone)]
pub struct ConnectivityRuleMapperProjector<FIQ: FeagiIndexQuantization> {
    source_layout: NeuronLayoutVoxel<FIQ>,
    destination_layout: NeuronLayoutVoxel<FIQ>,
    axes: ProjectorAxes,
    number_pairs: AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperProjector<FIQ> {
    /// Counts the positions connected along each axis, and validates that the resulting number of
    /// neuron pairs fits the synapse index quantization
    fn new(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        axes: ProjectorAxes,
    ) -> Result<Self, ConnectivityRuleMapperInitError> {
        let (source_size, source_density) = voxel_size_and_density(&source_layout);
        let (destination_size, destination_density) = voxel_size_and_density(&destination_layout);

        // The axes are independent, so the counts per axis can be multiplied. None is larger than the
        // longer one of its two axes, so adding one up cannot overflow
        let other = axes.other_axis();
        let [x, y, z] = [0, 1, 2].map(|source_axis| {
            let (source_length, destination_length) = (source_size[source_axis], destination_size[other[source_axis]]);
            (0..source_length).map(|position| scaled_positions(position, source_length, destination_length).len()).sum::<usize>()
        });

        Ok(Self {
            source_layout,
            destination_layout,
            axes,
            // Every neuron of a source voxel connects to every neuron of its destination voxels
            number_pairs: checked_pair_count::<FIQ>(&[x, y, z, source_density, destination_density])?,
        })
    }
}

impl<FIQ: FeagiIndexQuantization> From<ConnectivityRuleMapperProjector<FIQ>> for ConnectivityRuleMapperEnum<FIQ> {
    fn from(value: ConnectivityRuleMapperProjector<FIQ>) -> Self {
        ConnectivityRuleMapperEnum::Projector(value)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapper<FIQ> for ConnectivityRuleMapperProjector<FIQ> {
    type InitParameters = ProjectorAxes;

    fn init_generator(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        parameters: Self::InitParameters,
    ) -> Result<Self, ConnectivityRuleMapperInitError> {
        Self::new(source_layout, destination_layout, parameters)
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
        let ([source_x, source_y, source_z], _) = voxel_size_and_density(&self.source_layout);
        let (destination_size, _) = voxel_size_and_density(&self.destination_layout);
        let [to_x, to_y, to_z] = self.axes.other_axis();

        // One block per source voxel, so nothing can be connected twice
        let blocks = (0..source_z).flat_map(move |z| {
            let range_z = scaled_positions(z, source_z, destination_size[to_z]);
            (0..source_y).flat_map(move |y| {
                let range_y = scaled_positions(y, source_y, destination_size[to_y]);
                let range_z = range_z.clone();
                (0..source_x).map(move |x| {
                    let range_x = scaled_positions(x, source_x, destination_size[to_x]);
                    // Swapping 2 axes is its own opposite, so this is also where each destination axis
                    // comes from
                    let from = [&range_x, &range_y, &range_z];
                    ConnectedBlock { source: [x, y, z], destination: [to_x, to_y, to_z].map(|axis| from[axis].clone()) }
                })
            })
        });
        block_synapses(&self.source_layout, &self.destination_layout, self.number_pairs, blocks)
    }
}

//region Internal

impl ProjectorAxes {
    /// The axis (0 to 2 for X to Z) of the other area that each axis is paired with. Works in both
    /// directions, as at most 2 axes are swapped
    fn other_axis(&self) -> [usize; 3] {
        match self {
            ProjectorAxes::Straight => [0, 1, 2],
            ProjectorAxes::SwappedXY => [1, 0, 2],
            ProjectorAxes::SwappedYZ => [0, 2, 1],
            ProjectorAxes::SwappedXZ => [2, 1, 0],
        }
    }
}

/// The positions on a destination axis that a position on a source axis is scaled to.
///
/// Divides 32 bit floats and rounds down, exactly as FEAGI always did, so that genomes keep their
/// wiring. This can differ by one from what exact math would give, where a position falls right on a
/// boundary. Where both lengths are in the thousands and almost the same, it can also leave the last
/// source position without any
fn scaled_positions(source_position: usize, source_length: usize, destination_length: usize) -> Range<usize> {
    if source_length == destination_length {
        source_position..source_position + 1
    } else if source_length > destination_length {
        let ratio = source_length as f32 / destination_length as f32;
        let position = (source_position as f32 / ratio) as usize;
        // May round up to the end of the axis
        if position < destination_length { position..position + 1 } else { 0..0 }
    } else {
        // All that scale back to the source position. That never goes down along the axis, so they are
        // next to each other
        let ratio = destination_length as f32 / source_length as f32;
        let scaled_back = |position: usize| (position as f32 / ratio) as usize;
        let start = first_position(destination_length, |position| scaled_back(position) >= source_position);
        let end = first_position(destination_length, |position| scaled_back(position) > source_position);
        start..end
    }
}

/// The first position on an axis for which `is_reached` is true, or its length if there is none. Once
/// true, it MUST stay so for all positions after
fn first_position(length: usize, is_reached: impl Fn(usize) -> bool) -> usize {
    let (mut start, mut end) = (0, length);
    while start < end {
        let middle = start + (end - start) / 2;
        if is_reached(middle) { end = middle } else { start = middle + 1 }
    }
    start
}

//endregion
