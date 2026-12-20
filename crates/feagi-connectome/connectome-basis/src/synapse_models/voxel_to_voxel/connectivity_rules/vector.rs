use crate::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::neuron_layout::NeuronLayoutParameters;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::connectivity_rules::{checked_pair_count, ConnectivityRuleMapperInitError, ConnectivityRuleMapper, ConnectivityRuleMapperEnum, numbered_synapses, VoxelToVoxelGeneratedSynapseMapping, ConnectivityRuleMapperInitParameters};
use core::ops::Range;
use serde::{Deserialize, Serialize};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::voxels::{CorticalAreaVoxelCoordinates, CorticalAreaVoxelLinearIndex};
use crate::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, AxonBundleLocalSynapseIndex, SynapseCount};

/// Connectivity Generator that connects source voxels to a destination voxels by a delta. A delta given more than
/// once connects only once
#[derive(Debug, Clone)]
pub struct ConnectivityRuleMapperVector<FIQ: FeagiIndexQuantization> {
    source_layout: NeuronLayoutVoxel<FIQ>,
    destination_layout: NeuronLayoutVoxel<FIQ>,
    number_pairs: AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>,
    number_skipped: SynapseCount<FIQ::SynapseIndexCountQuant>,
    offsets: Vec<ConnectivityRuleVectorElement<FIQ>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct ConnectivityRuleVectorParameters<FIQ: FeagiIndexQuantization>(
    pub Vec<ConnectivityRuleVectorElement<FIQ>>
);

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperInitParameters<FIQ> for ConnectivityRuleVectorParameters<FIQ> {}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperVector<FIQ> {
    /// Counts the voxel pairs each offset keeps within both layouts (the rest are skipped), and
    /// validates that the resulting number of neuron pairs fits the synapse index quantization
    fn new(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        offsets: Vec<ConnectivityRuleVectorElement<FIQ>>, // TODO disallow empty vecs
    ) -> Result<Self, ConnectivityRuleMapperInitError> {
        let [source_x, source_y, source_z, source_density] =
            source_layout.get_cortical_layout_context().as_slice().map(|axis| axis.quant_to_usize());
        let [destination_x, destination_y, destination_z, destination_density] =
            destination_layout.get_cortical_layout_context().as_slice().map(|axis| axis.quant_to_usize());
        let source_voxel_count = source_x * source_y * source_z;

        let offsets = without_repeats(offsets);

        // Offsets are pure translations, so the source voxels that land inside the destination
        // form a box per element. No need to walk the voxels to count them
        let mut valid_voxel_pairs: usize = 0;
        let mut skipped_voxel_pairs: usize = 0;
        for element in &offsets {
            let [range_x, range_y, range_z] = element.valid_source_ranges(
                [source_x, source_y, source_z],
                [destination_x, destination_y, destination_z],
            );
            let element_valid = range_x.len() * range_y.len() * range_z.len();
            valid_voxel_pairs = valid_voxel_pairs.checked_add(element_valid)
                .ok_or(ConnectivityRuleMapperInitError::TooManySynapses)?;
            skipped_voxel_pairs = skipped_voxel_pairs.saturating_add(source_voxel_count - element_valid);
        }

        // Every neuron of a valid source voxel connects to every neuron of its destination voxel
        let number_pairs = checked_pair_count::<FIQ>(&[
            valid_voxel_pairs,
            source_density,
            destination_density,
        ])?;

        Ok(Self {
            source_layout,
            destination_layout,
            number_pairs,
            // A skipped voxel pair skips every neuron pair between the two voxels
            number_skipped: SynapseCount::quant_from_usize_unchecked(
                skipped_voxel_pairs.saturating_mul(source_density).saturating_mul(destination_density)
            ),
            offsets,
        })
    }
}

impl<FIQ: FeagiIndexQuantization> From<ConnectivityRuleMapperVector<FIQ>> for ConnectivityRuleMapperEnum<FIQ> {
    fn from(value: ConnectivityRuleMapperVector<FIQ>) -> Self {
        ConnectivityRuleMapperEnum::Vector(value)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapper<FIQ> for ConnectivityRuleMapperVector<FIQ> {
    type InitParameters = ConnectivityRuleVectorParameters<FIQ>;

    fn init_generator(source_layout: NeuronLayoutVoxel<FIQ>, destination_layout: NeuronLayoutVoxel<FIQ>, parameters: Self::InitParameters) -> Result<Self, ConnectivityRuleMapperInitError> {
        Self::new(
            source_layout,
            destination_layout,
            parameters.0
        )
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
        self.number_skipped
    }

    fn into_enum(self) -> ConnectivityRuleMapperEnum<FIQ> {
        ConnectivityRuleMapperEnum::Vector(self)
    }

    fn iter(&self) -> impl ExactSizeIterator<Item=VoxelToVoxelGeneratedSynapseMapping<FIQ>> {
        // for each offset element, we go over each source voxel, then we get the coordinate of the
        // xyz delta (depending on the bool, we go positive or negative in that direction). If the
        // resultant voxel coordinate is out of bounds for the destination, it is skipped. If not,
        // we connect every neuron from the source voxel to the given destination voxel. Do this
        // for every source voxel, then do the next element.
        let (source_layout, destination_layout) = (&self.source_layout, &self.destination_layout);
        let [source_x, source_y, source_z, source_density] =
            self.source_dims().as_slice().map(|axis| axis.quant_to_usize());
        let [destination_x, destination_y, destination_z, destination_density] =
            self.destination_dims().as_slice().map(|axis| axis.quant_to_usize());
        let pairs_per_voxel_pair = source_density * destination_density;

        // Only the source voxels whose destination is in bounds are walked, using the same ranges
        // the constructor counted with, so nothing needs checking per voxel
        let mut pairs = self.offsets.iter()
            .flat_map(move |element| {
                let [offset_x, offset_y, offset_z] = element.axis_offsets();
                let [range_x, range_y, range_z] = element.valid_source_ranges(
                    [source_x, source_y, source_z],
                    [destination_x, destination_y, destination_z],
                );
                range_z.flat_map(move |z| {
                    let range_x = range_x.clone();
                    range_y.clone().flat_map(move |y| range_x.clone().map(move |x| [x, y, z]))
                }).map(move |[x, y, z]| {
                    (
                        voxel_coordinates::<FIQ>([x, y, z]),
                        voxel_coordinates::<FIQ>([
                            offset_axis_position(x, offset_x),
                            offset_axis_position(y, offset_y),
                            offset_axis_position(z, offset_z),
                        ]),
                    )
                })
            })
            .flat_map(move |(source_voxel, destination_voxel)| {
                (0..pairs_per_voxel_pair).map(move |pair_index| {
                    (
                        source_layout.voxel_neuron_to_index(&source_voxel, pair_index / destination_density),
                        destination_layout.voxel_neuron_to_index(&destination_voxel, pair_index % destination_density),
                    )
                })
            });

        // The chain above cannot report its own length, so it is driven by the pair count the
        // constructor calculated from the same ranges
        numbered_synapses((0..self.number_pairs.quant_to_usize()).map(move |_| {
            pairs.next().expect("number_pairs is calculated from the same ranges as the pairs")
        }))
    }
}


//region Internal

/// One axis of an offset: (is positive, distance)
type AxisOffset = (bool, usize);

/// The positions along one source axis whose offset position fits within the destination axis
fn valid_source_range(
    source_length: usize,
    destination_length: usize,
    (is_positive, distance): AxisOffset,
) -> Range<usize> {
    let (start, end) = if is_positive {
        (0, source_length.min(destination_length.saturating_sub(distance)))
    } else {
        (distance, source_length.min(destination_length.saturating_add(distance)))
    };
    start..end.max(start)
}

/// Moves a position along one axis by the given offset. The position MUST come from
/// `valid_source_range` for the same offset!
fn offset_axis_position(position: usize, (is_positive, distance): AxisOffset) -> usize {
    if is_positive { position + distance } else { position - distance }
}

fn voxel_coordinates<FIQ: FeagiIndexQuantization>(
    [x, y, z]: [usize; 3],
) -> CorticalAreaVoxelCoordinates<FIQ::NeuronIndexCountQuant> {
    CorticalAreaVoxelCoordinates::new_from_usizes_unchecked([x, y, z])
}

/// Drops every offset that is the same as an earlier one, as two different ones never connect the same pair of voxels
fn without_repeats<FIQ: FeagiIndexQuantization>(mut offsets: Vec<ConnectivityRuleVectorElement<FIQ>>) -> Vec<ConnectivityRuleVectorElement<FIQ>> {
    // Sorting puts those that are the same next to each other, the first one given first
    let mut sorted: Vec<([AxisOffset; 3], usize)> = offsets.iter().enumerate().map(|(index, offset)| (offset.axis_offsets(), index)).collect();
    sorted.sort_unstable();
    let mut is_repeat = vec![false; offsets.len()];
    for neighbours in sorted.windows(2) {
        is_repeat[neighbours[1].1] = neighbours[0].0 == neighbours[1].0;
    }
    let mut is_repeat = is_repeat.into_iter();
    offsets.retain(|_| !is_repeat.next().expect("there is one for every offset"));
    offsets
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleVectorElement<FIQ> {
    /// The XYZ offsets as plain (is positive, distance) values. A distance of 0 is always positive
    fn axis_offsets(&self) -> [AxisOffset; 3] {
        [&self.x, &self.y, &self.z].map(|(is_positive, distance)| {
            let distance = distance.quant_to_usize();
            (*is_positive || distance == 0, distance)
        })
    }

    /// The XYZ ranges of source voxels that this offset keeps within the destination dimensions
    fn valid_source_ranges(&self, source: [usize; 3], destination: [usize; 3]) -> [Range<usize>; 3] {
        let [offset_x, offset_y, offset_z] = self.axis_offsets();
        [
            valid_source_range(source[0], destination[0], offset_x),
            valid_source_range(source[1], destination[1], offset_y),
            valid_source_range(source[2], destination[2], offset_z),
        ]
    }
}

//endregion


/// Defines the offset in directions required. bool defines positive (true if positive, false if negative)
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound = "")]
pub struct ConnectivityRuleVectorElement<FIQ: FeagiIndexQuantization> {
    pub x: (bool, CorticalAreaVoxelLinearIndex<FIQ::NeuronIndexCountQuant>), // yes this is dumb, but I dont care to deal with signed quantization conversion rn
    pub y: (bool, CorticalAreaVoxelLinearIndex<FIQ::NeuronIndexCountQuant>),
    pub z: (bool, CorticalAreaVoxelLinearIndex<FIQ::NeuronIndexCountQuant>),
}
