use crate::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::connectivity_rules::{
    block_synapses, checked_pair_count, voxel_size_and_density, ConnectedBlock, ConnectivityRuleMapper, ConnectivityRuleMapperEnum,
    ConnectivityRuleMapperInitError, ConnectivityRuleMapperInitParameters, VoxelToVoxelGeneratedSynapseMapping,
};
use crate::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, SynapseCount};
use core::iter::StepBy;
use core::ops::Range;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use serde::{Deserialize, Serialize};

/// Ways to work out which voxels a source voxel connects to, from nothing but its position and the sizes
/// of both areas. A new one needs an entry here, its formulas below, and to be listed with the innate
/// rules of a genome.
///
/// Saved by position in this list, so only ever append to it!
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ConnectivityFunction {
    /// Only the last voxel of the source (the one furthest along all axes) connects, to the first voxel
    /// of the destination
    LastToFirst,
    /// Only the first voxel of the source connects, to the last voxel of the destination
    FirstToLast,
    /// Each voxel connects to the one after its own position in the destination: along X, then at the
    /// start of the next Y, then at the start of the next Z. There is none after the last voxel of the
    /// destination. A position past the end of an axis counts as being at its end
    Sweeper,
    /// If the source has more voxels than the destination, it is folded into it: every destination size
    /// along an axis, it starts over. Otherwise it is repeated side by side until the destination is full
    Tile,
    /// Each layer of the destination along Z shows the source turned around its center, stretched to the
    /// size of the destination: from -90 degrees in the first layer to 90 degrees in the last, in even
    /// steps. A single layer is not turned. Voxels turned out of the destination are skipped, and which
    /// layer of the source a voxel is in makes no difference. An axis of a single voxel is treated as one
    /// of 2, so its voxel is not at the center
    RotatorZ,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperInitParameters<FIQ> for ConnectivityFunction {
    const IS_INNATE: bool = true;
}

/// Connectivity Generator (Voxel to Voxel) that connects each source voxel to what a built in function
/// gives for it. No User Parameters
#[derive(Debug, Clone)]
pub struct ConnectivityRuleMapperFunction<FIQ: FeagiIndexQuantization> {
    source_layout: NeuronLayoutVoxel<FIQ>,
    destination_layout: NeuronLayoutVoxel<FIQ>,
    function: ConnectivityFunction,
    number_pairs: AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperFunction<FIQ> {
    /// Validates that the number of neuron pairs fits the synapse index quantization
    fn new(
        source_layout: NeuronLayoutVoxel<FIQ>,
        destination_layout: NeuronLayoutVoxel<FIQ>,
        function: ConnectivityFunction,
    ) -> Result<Self, ConnectivityRuleMapperInitError> {
        let (source_size, source_density) = voxel_size_and_density(&source_layout);
        let (destination_size, destination_density) = voxel_size_and_density(&destination_layout);
        // There is no need to count any further than what fits
        let most = FIQ::SynapseIndexCountQuant::QUANT_MAX_USIZE;
        let voxel_pairs = function.number_voxel_pairs(source_size, destination_size, most).ok_or(ConnectivityRuleMapperInitError::TooManySynapses)?;

        Ok(Self {
            source_layout,
            destination_layout,
            function,
            // Every neuron of a source voxel connects to every neuron of its destination voxels
            number_pairs: checked_pair_count::<FIQ>(&[voxel_pairs, source_density, destination_density])?,
        })
    }
}

impl<FIQ: FeagiIndexQuantization> From<ConnectivityRuleMapperFunction<FIQ>> for ConnectivityRuleMapperEnum<FIQ> {
    fn from(value: ConnectivityRuleMapperFunction<FIQ>) -> Self {
        ConnectivityRuleMapperEnum::Function(value)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapper<FIQ> for ConnectivityRuleMapperFunction<FIQ> {
    type InitParameters = ConnectivityFunction;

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
        // Only the rotator names voxels that can be outside the destination: one for each source voxel and
        // destination layer
        let possible = match self.function {
            ConnectivityFunction::RotatorZ => {
                let [_, _, layers, destination_density] = self.destination_dims().as_slice().map(|axis| axis.quant_to_usize());
                self.source_dims().number_contained_elements().quant_to_usize().saturating_mul(layers).saturating_mul(destination_density)
            }
            _ => return SynapseCount::QUANT_ZERO,
        };
        SynapseCount::quant_try_from_usize(possible.saturating_sub(self.number_pairs.quant_to_usize())).unwrap_or(SynapseCount::QUANT_MAX)
    }

    fn into_enum(self) -> ConnectivityRuleMapperEnum<FIQ> {
        ConnectivityRuleMapperEnum::Function(self)
    }

    fn iter(&self) -> impl ExactSizeIterator<Item = VoxelToVoxelGeneratedSynapseMapping<FIQ>> {
        let function = self.function;
        let (source_size, _) = voxel_size_and_density(&self.source_layout);
        let (destination_size, _) = voxel_size_and_density(&self.destination_layout);
        let [range_x, range_y, range_z] = function.source_ranges(source_size);

        // A source voxel is only visited once per turn, every turn has destination voxels of its own, and no
        // row holds a position twice, so nothing can be connected twice. Rows have gaps, so each destination
        // voxel is a block of its own
        let blocks = function.turns(destination_size).flat_map(move |turn| {
            let (range_x, range_y) = (range_x.clone(), range_y.clone());
            range_z.clone().flat_map(move |z| {
                let range_x = range_x.clone();
                range_y.clone().flat_map(move |y| range_x.clone().map(move |x| [x, y, z]))
            }).flat_map(move |source| {
                let [row_x, row_y, row_z] = function.destination_rows(&turn, source, source_size, destination_size);
                row_z.flat_map(move |z| {
                    let row_x = row_x.clone();
                    row_y.clone().flat_map(move |y| row_x.clone().map(move |x| {
                        ConnectedBlock { source, destination: [x..x + 1, y..y + 1, z..z + 1] }
                    }))
                })
            })
        });
        block_synapses(&self.source_layout, &self.destination_layout, self.number_pairs, blocks)
    }
}

//region Internal

/// Positions on an axis that are all the same distance apart
type PositionRow = StepBy<Range<usize>>;

impl ConnectivityFunction {
    /// How many voxel pairs are connected. None if there are more than fit a usize, or more than the given
    /// limit where they have to be counted one by one
    fn number_voxel_pairs(&self, source_size: [usize; 3], destination_size: [usize; 3], most: usize) -> Option<usize> {
        if source_size.contains(&0) || destination_size.contains(&0) {
            return Some(0);
        }
        match self {
            ConnectivityFunction::LastToFirst | ConnectivityFunction::FirstToLast => Some(1),
            ConnectivityFunction::Sweeper => {
                // All but those at the last voxel of the destination, or past it, along every axis
                let without_next = [0, 1, 2].map(|axis| source_size[axis].saturating_sub(destination_size[axis] - 1));
                Some(voxel_count(source_size)? - voxel_count(without_next)?)
            }
            // Folding connects every source voxel once, repeating reaches every destination voxel once
            ConnectivityFunction::Tile => Some(voxel_count(source_size)?.max(voxel_count(destination_size)?)),
            ConnectivityFunction::RotatorZ => {
                // There is no formula for how many are turned out of the destination. Every layer of the
                // source connects the same, so only one is looked at
                let most_per_layer = most / source_size[2];
                self.turns(destination_size)
                    .flat_map(|turn| (0..source_size[1]).flat_map(move |y| (0..source_size[0]).map(move |x| (turn, [x, y, 0]))))
                    .filter(|(turn, source)| turned_voxel(turn, *source, source_size, destination_size).is_some())
                    .try_fold(0usize, |total, _| Some(total + 1).filter(|total| *total <= most_per_layer))?
                    .checked_mul(source_size[2])
            }
        }
    }

    /// Every turn in which the source voxels are gone through. Only the rotator has more than one, and one
    /// that turns anything
    fn turns(&self, destination_size: [usize; 3]) -> impl Iterator<Item = Turn> + use<> {
        let number_turns = match self {
            ConnectivityFunction::RotatorZ => destination_size[2],
            _ => 1,
        };
        (0..number_turns).map(move |layer| Turn::of_layer(layer, number_turns))
    }

    /// The source voxels that can connect to anything, as a range per axis
    fn source_ranges(&self, source_size: [usize; 3]) -> [Range<usize>; 3] {
        match self {
            ConnectivityFunction::LastToFirst => source_size.map(last_position),
            ConnectivityFunction::FirstToLast => source_size.map(first_position),
            ConnectivityFunction::Sweeper | ConnectivityFunction::Tile | ConnectivityFunction::RotatorZ => source_size.map(|length| 0..length),
        }
    }

    /// The destination positions of a source voxel along each axis, in the given turn. It connects to every
    /// combination of them. MUST NOT be called if an area has no voxels. Iterating never does, as the pair
    /// count is 0 then
    fn destination_rows(&self, turn: &Turn, source: [usize; 3], source_size: [usize; 3], destination_size: [usize; 3]) -> [PositionRow; 3] {
        match self {
            ConnectivityFunction::LastToFirst => destination_size.map(|length| first_position(length).step_by(1)),
            ConnectivityFunction::FirstToLast => destination_size.map(|length| last_position(length).step_by(1)),
            ConnectivityFunction::Sweeper => rows_of_voxel(next_voxel(source, destination_size)),
            ConnectivityFunction::RotatorZ => rows_of_voxel(turned_voxel(turn, source, source_size, destination_size)),
            ConnectivityFunction::Tile if voxel_count(source_size) > voxel_count(destination_size) => {
                rows_of_voxel(Some([0, 1, 2].map(|axis| source[axis] % destination_size[axis])))
            }
            // Empty for a source position that is past the end of a shorter destination axis
            ConnectivityFunction::Tile => [0, 1, 2].map(|axis| (source[axis]..destination_size[axis]).step_by(source_size[axis])),
        }
    }
}

/// How far the rotator turns the source for one layer of the destination
#[derive(Debug, Clone, Copy)]
struct Turn {
    layer: usize,
    sine: f64,
    cosine: f64,
}

impl Turn {
    /// From -90 degrees for the first layer to 90 degrees for the last. Not turned if it is the only one.
    ///
    /// The sine and cosine are from `libm` and not from the standard library, as that takes them from the
    /// platform. Where a voxel ends up right between two others, their last digit decides which one it is,
    /// so genomes would be wired differently per platform
    fn of_layer(layer: usize, number_layers: usize) -> Self {
        let degrees = if number_layers <= 1 {
            0.0
        } else {
            -90.0 + 180.0 * (layer as f64 / (number_layers - 1) as f64)
        };
        let radians = degrees.to_radians();
        Turn { layer, sine: libm::sin(radians), cosine: libm::cos(radians) }
    }
}

/// Where the rotator puts a source voxel in the layer of the given turn. None if that is outside of the
/// destination.
///
/// The order of these operations is part of the result, as it decides the rounding. They MUST stay as they
/// are for genomes to keep their wiring!
fn turned_voxel(turn: &Turn, source: [usize; 3], source_size: [usize; 3], destination_size: [usize; 3]) -> Option<[usize; 3]> {
    // From the first to the last position of an axis. An axis of 1 counts as one of 2
    let span = |length: usize| length.saturating_sub(1).max(1) as f64;
    let [center_x, center_y] = [0, 1].map(|axis| span(destination_size[axis]) / 2.0);
    let [from_center_x, from_center_y] = [(0, center_x), (1, center_y)].map(|(axis, center)| {
        source[axis] as f64 / span(source_size[axis]) * span(destination_size[axis]) - center
    });

    let x = libm::round(center_x + turn.cosine * from_center_x + turn.sine * from_center_y);
    let y = libm::round(center_y - turn.sine * from_center_x + turn.cosine * from_center_y);
    let is_inside = |position: f64, axis: usize| position >= 0.0 && position < destination_size[axis] as f64;
    (is_inside(x, 0) && is_inside(y, 1)).then_some([x as usize, y as usize, turn.layer])
}

/// Only the given voxel, or nothing
fn rows_of_voxel(voxel: Option<[usize; 3]>) -> [PositionRow; 3] {
    match voxel {
        Some(voxel) => voxel.map(|position| (position..position + 1).step_by(1)),
        None => [0, 1, 2].map(|_| (0..0).step_by(1)),
    }
}

/// None if there are more than fit a usize
fn voxel_count(size: [usize; 3]) -> Option<usize> {
    size[0].checked_mul(size[1])?.checked_mul(size[2])
}

/// The first position of an axis, as a range. Empty if the axis is
fn first_position(length: usize) -> Range<usize> {
    0..length.min(1)
}

/// The last position of an axis, as a range. Empty if the axis is
fn last_position(length: usize) -> Range<usize> {
    length.saturating_sub(1)..length
}

/// The voxel after the given one in an area of the given size, going along X first, then Y, then Z. A
/// position past the end of an axis counts as being at its end. None after the last voxel
fn next_voxel(voxel: [usize; 3], size: [usize; 3]) -> Option<[usize; 3]> {
    let [x, y, z] = [0, 1, 2].map(|axis| voxel[axis].min(size[axis] - 1));
    if x + 1 < size[0] {
        Some([x + 1, y, z])
    } else if y + 1 < size[1] {
        Some([0, y + 1, z])
    } else if z + 1 < size[2] {
        Some([0, 0, z + 1])
    } else {
        None
    }
}

//endregion
