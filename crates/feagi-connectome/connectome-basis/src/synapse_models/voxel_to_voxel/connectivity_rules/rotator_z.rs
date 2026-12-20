use crate::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::quantization_levels::FeagiIndexQuantization;
use crate::synapse_models::voxel_to_voxel::connectivity_rules::basis::{every_voxel, only};
use crate::synapse_models::voxel_to_voxel::connectivity_rules::{
    block_synapses, checked_pair_count, voxel_size_and_density, ConnectedBlock, ConnectivityRuleMapper, ConnectivityRuleMapperEnum,
    ConnectivityRuleMapperInitError, VoxelToVoxelGeneratedSynapseMapping,
};
use crate::synapse_models::voxel_to_voxel::{AxonBundleLocalSynapseCount, SynapseCount};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

/// Connectivity Generator (Voxel to Voxel) that shows the source turned around its center in each layer of the
/// destination along Z, stretched to the size of the destination: from -90 degrees in the first layer to 90
/// degrees in the last, in even steps. A single layer is not turned. Voxels turned out of the destination are
/// skipped, and which layer of the source a voxel is in makes no difference. An axis of a single voxel is
/// treated as one of 2, so its voxel is not at the center. No User Parameters
#[derive(Debug, Clone)]
pub struct ConnectivityRuleMapperRotatorZ<FIQ: FeagiIndexQuantization> {
    source_layout: NeuronLayoutVoxel<FIQ>,
    destination_layout: NeuronLayoutVoxel<FIQ>,
    number_pairs: AxonBundleLocalSynapseCount<FIQ::SynapseIndexCountQuant>,
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapperRotatorZ<FIQ> {
    /// Validates that the number of neuron pairs fits the synapse index quantization
    fn new(source_layout: NeuronLayoutVoxel<FIQ>, destination_layout: NeuronLayoutVoxel<FIQ>) -> Result<Self, ConnectivityRuleMapperInitError> {
        let (source_size, source_density) = voxel_size_and_density(&source_layout);
        let (destination_size, destination_density) = voxel_size_and_density(&destination_layout);
        // There is no need to count any further than what fits
        let most = FIQ::SynapseIndexCountQuant::QUANT_MAX_USIZE;
        let voxel_pairs = number_voxel_pairs(source_size, destination_size, most).ok_or(ConnectivityRuleMapperInitError::TooManySynapses)?;
        // Every neuron of a source voxel connects to every neuron of its destination voxels
        let number_pairs = checked_pair_count::<FIQ>(&[voxel_pairs, source_density, destination_density])?;

        Ok(Self { source_layout, destination_layout, number_pairs })
    }
}

impl<FIQ: FeagiIndexQuantization> From<ConnectivityRuleMapperRotatorZ<FIQ>> for ConnectivityRuleMapperEnum<FIQ> {
    fn from(value: ConnectivityRuleMapperRotatorZ<FIQ>) -> Self {
        ConnectivityRuleMapperEnum::RotatorZ(value)
    }
}

impl<FIQ: FeagiIndexQuantization> ConnectivityRuleMapper<FIQ> for ConnectivityRuleMapperRotatorZ<FIQ> {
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
        // It names one voxel for each source voxel and destination layer, which can be outside the destination
        let [_, _, layers, destination_density] = self.destination_dims().as_slice().map(|axis| axis.quant_to_usize());
        let possible = self.source_dims().number_contained_elements().quant_to_usize().saturating_mul(layers).saturating_mul(destination_density);
        SynapseCount::quant_try_from_usize(possible.saturating_sub(self.number_pairs.quant_to_usize())).unwrap_or(SynapseCount::QUANT_MAX)
    }

    fn into_enum(self) -> ConnectivityRuleMapperEnum<FIQ> {
        ConnectivityRuleMapperEnum::RotatorZ(self)
    }

    fn iter(&self) -> impl ExactSizeIterator<Item = VoxelToVoxelGeneratedSynapseMapping<FIQ>> {
        let (source_size, _) = voxel_size_and_density(&self.source_layout);
        let (destination_size, _) = voxel_size_and_density(&self.destination_layout);
        // A source voxel is only visited once per turn, and every turn has destination voxels of its own, so nothing
        // can be connected twice
        let blocks = every_turn(destination_size).flat_map(move |turn| {
            every_voxel(source_size).filter_map(move |source| {
                turned_voxel(&turn, source, source_size, destination_size).map(|turned| ConnectedBlock { source, destination: only(turned) })
            })
        });
        block_synapses(&self.source_layout, &self.destination_layout, self.number_pairs, blocks)
    }
}

//region Internal

/// How many voxel pairs are connected. None if there are more than `most`
fn number_voxel_pairs(source_size: [usize; 3], destination_size: [usize; 3], most: usize) -> Option<usize> {
    if source_size.contains(&0) || destination_size.contains(&0) {
        return Some(0);
    }
    // There is no formula for how many are turned out of the destination. Every layer of the source connects
    // the same, so only one is looked at
    let most_per_layer = most / source_size[2];
    every_turn(destination_size)
        .flat_map(|turn| every_voxel([source_size[0], source_size[1], 1]).map(move |source| (turn, source)))
        .filter(|(turn, source)| turned_voxel(turn, *source, source_size, destination_size).is_some())
        .try_fold(0usize, |total, _| Some(total + 1).filter(|total| *total <= most_per_layer))?
        .checked_mul(source_size[2])
}

/// One per layer of the destination
fn every_turn(destination_size: [usize; 3]) -> impl Iterator<Item = Turn> {
    let number_layers = destination_size[2];
    (0..number_layers).map(move |layer| Turn::of_layer(layer, number_layers))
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

//endregion
