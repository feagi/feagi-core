//! The built in function rules (last to first, first to last, sweeper and tile), against what the old
//! core connected. The rotator is one too, but has a test file of its own

use connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationMini, FeagiIndexQuantizationStandard};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::function::{ConnectivityFunction, ConnectivityRuleMapperFunction};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapper, ConnectivityRuleMapperInitError};
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::DimensionalCorticalAreaDimensions;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use std::collections::BTreeSet;

type Fiq = FeagiIndexQuantizationStandard;

const FUNCTIONS: [ConnectivityFunction; 4] =
    [ConnectivityFunction::LastToFirst, ConnectivityFunction::FirstToLast, ConnectivityFunction::Sweeper, ConnectivityFunction::Tile];

/// Source size, destination size, and for each source voxel the numbers of the destination voxels it
/// connects to. Voxels are numbered along X first, then Y, then Z
type OldCoreResult = (ConnectivityFunction, [usize; 3], [usize; 3], &'static [&'static [usize]]);

/// Made by running `next_sweep_position` and `tile_destinations` of the old core, not by hand
const OLD_CORE: &[OldCoreResult] = &[
    (ConnectivityFunction::Sweeper, [3, 2, 2], [3, 2, 2], &[&[1], &[2], &[3], &[4], &[5], &[6], &[7], &[8], &[9], &[10], &[11], &[]]),
    (ConnectivityFunction::Sweeper, [4, 1, 1], [2, 2, 1], &[&[1], &[2], &[2], &[2]]),
    (ConnectivityFunction::Tile, [5, 1, 1], [2, 1, 1], &[&[0], &[1], &[0], &[1], &[0]]),
    (ConnectivityFunction::Tile, [2, 1, 1], [5, 1, 1], &[&[0, 2, 4], &[1, 3]]),
    (ConnectivityFunction::Tile, [4, 2, 1], [2, 4, 1], &[&[0, 4], &[1, 5], &[], &[], &[2, 6], &[3, 7], &[], &[]]),
    (ConnectivityFunction::Tile, [4, 1, 1], [2, 4, 1], &[&[0, 2, 4, 6], &[1, 3, 5, 7], &[], &[]]),
    (ConnectivityFunction::Tile, [5, 4, 1], [2, 6, 1], &[&[0], &[1], &[0], &[1], &[0], &[2], &[3], &[2], &[3], &[2], &[4], &[5], &[4], &[5], &[4], &[6], &[7], &[6], &[7], &[6]]),
];

/// XYZ, then neurons per voxel
fn layout<F: FeagiIndexQuantization>([x, y, z]: [usize; 3], density: usize) -> NeuronLayoutVoxel<F> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([x, y, z, density]))
}

fn mapper(function: ConnectivityFunction, source: [usize; 3], destination: [usize; 3]) -> ConnectivityRuleMapperFunction<Fiq> {
    ConnectivityRuleMapperFunction::init_generator(layout(source, 1), layout(destination, 1), function).unwrap()
}

/// The neuron index pairs of a mapper. Fails if the synapses are not numbered in order, if any is made
/// twice, or if the count is too high. One that is too low leaves synapses out, so compare the result!
fn pairs_of(mapper: &impl ConnectivityRuleMapper<Fiq>) -> BTreeSet<(usize, usize)> {
    let pairs: Vec<(usize, usize)> = mapper.iter().enumerate().map(|(position, synapse)| {
        assert_eq!(synapse.synapse_index.quant_to_usize(), position);
        (synapse.source_neuron_index.quant_to_usize(), synapse.destination_neuron_index.quant_to_usize())
    }).collect();
    assert_eq!(pairs.len(), mapper.number_of_neuron_pairs().quant_to_usize());
    let distinct: BTreeSet<(usize, usize)> = pairs.iter().copied().collect();
    assert_eq!(distinct.len(), pairs.len(), "a synapse was made twice");
    distinct
}

#[test]
fn voxels_connect_as_in_the_old_core() {
    for (function, source, destination, connected) in OLD_CORE {
        let expected: BTreeSet<(usize, usize)> = connected.iter().enumerate().flat_map(|(from, to)| to.iter().map(move |to| (from, *to))).collect();
        assert_eq!(pairs_of(&mapper(*function, *source, *destination)), expected, "{function:?} from {source:?} to {destination:?}");
    }
}

#[test]
fn only_the_corners_connect_from_last_to_first_and_back() {
    let (source, destination) = ([3, 4, 2], [2, 2, 5]);
    assert_eq!(pairs_of(&mapper(ConnectivityFunction::LastToFirst, source, destination)), BTreeSet::from([(23, 0)]));
    assert_eq!(pairs_of(&mapper(ConnectivityFunction::FirstToLast, source, destination)), BTreeSet::from([(0, 19)]));
}

/// Firing the first voxel and always what it connects to must visit every voxel once, in order
#[test]
fn the_sweeper_visits_a_whole_area() {
    let pairs = pairs_of(&mapper(ConnectivityFunction::Sweeper, [4, 3, 2], [4, 3, 2]));
    assert_eq!(pairs, (0..23).map(|voxel| (voxel, voxel + 1)).collect());
}

/// If two voxels connect, said another way than the mapper does: as a question about a given pair
fn connects(function: ConnectivityFunction, from: usize, to: usize, source: [usize; 3], destination: [usize; 3]) -> bool {
    let voxels = |size: [usize; 3]| size.iter().product::<usize>();
    let position = |voxel: usize, size: [usize; 3]| [voxel % size[0], voxel / size[0] % size[1], voxel / size[0] / size[1]];
    let (at, reached) = (position(from, source), position(to, destination));
    match function {
        ConnectivityFunction::LastToFirst => from == voxels(source) - 1 && to == 0,
        ConnectivityFunction::FirstToLast => from == 0 && to == voxels(destination) - 1,
        ConnectivityFunction::Sweeper => {
            // Voxels are numbered in the order it goes through them
            let [x, y, z] = [0, 1, 2].map(|axis| at[axis].min(destination[axis] - 1));
            to == x + destination[0] * (y + destination[1] * z) + 1
        }
        ConnectivityFunction::Tile if voxels(source) > voxels(destination) => (0..3).all(|axis| (at[axis] + destination[axis] - reached[axis]).is_multiple_of(destination[axis])),
        ConnectivityFunction::Tile => (0..3).all(|axis| reached[axis] % source[axis] == at[axis]),
        ConnectivityFunction::RotatorZ => unreachable!("not tested here"),
    }
}

/// Every mix of longer, equal and shorter axes
#[test]
fn all_sizes_connect_the_right_voxels() {
    let size = |number: usize| [1 + number % 4, 1 + number / 4 % 4, 1 + number / 16];
    for function in FUNCTIONS {
        for (source, destination) in (0..64).flat_map(|source| (0..64).map(move |destination| (size(source), size(destination)))) {
            let (sources, destinations) = (source.iter().product::<usize>(), destination.iter().product::<usize>());
            let expected: BTreeSet<(usize, usize)> = (0..sources).flat_map(|from| (0..destinations).map(move |to| (from, to)))
                .filter(|(from, to)| connects(function, *from, *to, source, destination))
                .collect();
            assert_eq!(pairs_of(&mapper(function, source, destination)), expected, "{function:?} from {source:?} to {destination:?}");
        }
    }
}

#[test]
fn every_neuron_of_a_voxel_connects_to_every_neuron_of_the_other() {
    for (function, from, to) in [
        // Of 3 voxels in a row, the neurons of one are 3 apart
        (ConnectivityFunction::LastToFirst, vec![[2, 5]], vec![[0, 3, 6]]),
        (ConnectivityFunction::FirstToLast, vec![[0, 3]], vec![[2, 5, 8]]),
        (ConnectivityFunction::Sweeper, vec![[0, 3], [1, 4]], vec![[1, 4, 7], [2, 5, 8]]),
        (ConnectivityFunction::Tile, vec![[0, 3], [1, 4], [2, 5]], vec![[0, 3, 6], [1, 4, 7], [2, 5, 8]]),
    ] {
        let mapper = ConnectivityRuleMapperFunction::<Fiq>::init_generator(layout([3, 1, 1], 2), layout([3, 1, 1], 3), function).unwrap();
        let expected = from.into_iter().zip(to)
            .flat_map(|(from, to)| from.into_iter().flat_map(move |from| to.map(|to| (from, to))))
            .collect();
        assert_eq!(pairs_of(&mapper), expected, "{function:?}");
    }
}

/// Each of these only gets this many synapses by the number of neurons per voxel, or by the number of
/// voxels
#[test]
fn too_many_synapses_are_refused() {
    for function in FUNCTIONS {
        let refused = ConnectivityRuleMapperFunction::<Fiq>::init_generator(layout([2, 1, 1], 70_000), layout([2, 1, 1], 70_000), function);
        assert_eq!(refused.unwrap_err(), ConnectivityRuleMapperInitError::TooManySynapses, "{function:?}");
    }
    let refused = ConnectivityRuleMapperFunction::<FeagiIndexQuantizationMini>::init_generator(layout([200, 200, 1], 1), layout([100, 1, 1], 2), ConnectivityFunction::Tile);
    assert_eq!(refused.unwrap_err(), ConnectivityRuleMapperInitError::TooManySynapses);
}

/// Only looks at the corner voxels, not at all 4 billion
#[test]
fn huge_areas_connect_at_once() {
    let huge = [2000, 2000, 1000];
    let last = 2000 * 2000 * 1000 - 1;
    assert_eq!(pairs_of(&mapper(ConnectivityFunction::LastToFirst, huge, huge)), BTreeSet::from([(last, 0)]));
    assert_eq!(pairs_of(&mapper(ConnectivityFunction::FirstToLast, huge, huge)), BTreeSet::from([(0, last)]));
    assert_eq!(mapper(ConnectivityFunction::Sweeper, huge, huge).number_of_neuron_pairs().quant_to_usize(), last);
}
