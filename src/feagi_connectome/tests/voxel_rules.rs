//! The built in rules last to first, first to last, sweeper and tile, against what the old core connected.
//! The rotator has a test file of its own

use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationMini, FeagiIndexQuantizationStandard};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::first_to_last::ConnectivityRuleMapperFirstToLast;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::last_to_first::ConnectivityRuleMapperLastToFirst;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::sweeper::ConnectivityRuleMapperSweeper;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::tile::ConnectivityRuleMapperTile;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapper, ConnectivityRuleMapperEnum, ConnectivityRuleMapperInitError};
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::DimensionalCorticalAreaDimensions;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use std::collections::BTreeSet;

type Fiq = FeagiIndexQuantizationStandard;

/// The rules tested here, so that a test can go through them
#[derive(Clone, Copy, Debug)]
enum Rule {
    LastToFirst,
    FirstToLast,
    Sweeper,
    Tile,
}

fn try_mapper<F: FeagiIndexQuantization>(rule: Rule, source: NeuronLayoutVoxel<F>, destination: NeuronLayoutVoxel<F>) -> Result<ConnectivityRuleMapperEnum<F>, ConnectivityRuleMapperInitError> {
    Ok(match rule {
        Rule::LastToFirst => ConnectivityRuleMapperLastToFirst::init_generator(source, destination, ())?.into_enum(),
        Rule::FirstToLast => ConnectivityRuleMapperFirstToLast::init_generator(source, destination, ())?.into_enum(),
        Rule::Sweeper => ConnectivityRuleMapperSweeper::init_generator(source, destination, ())?.into_enum(),
        Rule::Tile => ConnectivityRuleMapperTile::init_generator(source, destination, ())?.into_enum(),
    })
}

const RULES: [Rule; 4] =
    [Rule::LastToFirst, Rule::FirstToLast, Rule::Sweeper, Rule::Tile];

/// Source size, destination size, and for each source voxel the numbers of the destination voxels it
/// connects to. Voxels are numbered along X first, then Y, then Z
type OldCoreResult = (Rule, [usize; 3], [usize; 3], &'static [&'static [usize]]);

/// Made by running `next_sweep_position` and `tile_destinations` of the old core, not by hand
const OLD_CORE: &[OldCoreResult] = &[
    (Rule::Sweeper, [3, 2, 2], [3, 2, 2], &[&[1], &[2], &[3], &[4], &[5], &[6], &[7], &[8], &[9], &[10], &[11], &[]]),
    (Rule::Sweeper, [4, 1, 1], [2, 2, 1], &[&[1], &[2], &[2], &[2]]),
    (Rule::Tile, [5, 1, 1], [2, 1, 1], &[&[0], &[1], &[0], &[1], &[0]]),
    (Rule::Tile, [2, 1, 1], [5, 1, 1], &[&[0, 2, 4], &[1, 3]]),
    (Rule::Tile, [4, 2, 1], [2, 4, 1], &[&[0, 4], &[1, 5], &[], &[], &[2, 6], &[3, 7], &[], &[]]),
    (Rule::Tile, [4, 1, 1], [2, 4, 1], &[&[0, 2, 4, 6], &[1, 3, 5, 7], &[], &[]]),
    (Rule::Tile, [5, 4, 1], [2, 6, 1], &[&[0], &[1], &[0], &[1], &[0], &[2], &[3], &[2], &[3], &[2], &[4], &[5], &[4], &[5], &[4], &[6], &[7], &[6], &[7], &[6]]),
];

/// XYZ, then neurons per voxel
fn layout<F: FeagiIndexQuantization>([x, y, z]: [usize; 3], density: usize) -> NeuronLayoutVoxel<F> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([x, y, z, density]))
}

fn mapper(rule: Rule, source: [usize; 3], destination: [usize; 3]) -> ConnectivityRuleMapperEnum<Fiq> {
    try_mapper(rule, layout(source, 1), layout(destination, 1)).unwrap()
}

/// The neuron index pairs of a mapper. Fails if the count is off, if the synapses are not numbered in
/// order, or if any is made twice
fn pairs_of(mapper: &ConnectivityRuleMapperEnum<Fiq>) -> BTreeSet<(usize, usize)> {
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    mapper.for_each_synapse(|synapse| {
        assert_eq!(synapse.synapse_index.quant_to_usize(), pairs.len());
        pairs.push((synapse.source_neuron_index.quant_to_usize(), synapse.destination_neuron_index.quant_to_usize()));
    });
    assert_eq!(pairs.len(), mapper.number_of_neuron_pairs().quant_to_usize());
    let distinct: BTreeSet<(usize, usize)> = pairs.iter().copied().collect();
    assert_eq!(distinct.len(), pairs.len(), "a synapse was made twice");
    distinct
}

#[test]
fn voxels_connect_as_in_the_old_core() {
    for (rule, source, destination, connected) in OLD_CORE {
        let expected: BTreeSet<(usize, usize)> = connected.iter().enumerate().flat_map(|(from, to)| to.iter().map(move |to| (from, *to))).collect();
        assert_eq!(pairs_of(&mapper(*rule, *source, *destination)), expected, "{rule:?} from {source:?} to {destination:?}");
    }
}

#[test]
fn only_the_corners_connect_from_last_to_first_and_back() {
    let (source, destination) = ([3, 4, 2], [2, 2, 5]);
    assert_eq!(pairs_of(&mapper(Rule::LastToFirst, source, destination)), BTreeSet::from([(23, 0)]));
    assert_eq!(pairs_of(&mapper(Rule::FirstToLast, source, destination)), BTreeSet::from([(0, 19)]));
}

/// Firing the first voxel and always what it connects to must visit every voxel once, in order
#[test]
fn the_sweeper_visits_a_whole_area() {
    let pairs = pairs_of(&mapper(Rule::Sweeper, [4, 3, 2], [4, 3, 2]));
    assert_eq!(pairs, (0..23).map(|voxel| (voxel, voxel + 1)).collect());
}

/// If two voxels connect, said another way than the mapper does: as a question about a given pair
fn connects(rule: Rule, from: usize, to: usize, source: [usize; 3], destination: [usize; 3]) -> bool {
    let voxels = |size: [usize; 3]| size.iter().product::<usize>();
    let position = |voxel: usize, size: [usize; 3]| [voxel % size[0], voxel / size[0] % size[1], voxel / size[0] / size[1]];
    let (at, reached) = (position(from, source), position(to, destination));
    match rule {
        Rule::LastToFirst => from == voxels(source) - 1 && to == 0,
        Rule::FirstToLast => from == 0 && to == voxels(destination) - 1,
        Rule::Sweeper => {
            // Voxels are numbered in the order it goes through them
            let [x, y, z] = [0, 1, 2].map(|axis| at[axis].min(destination[axis] - 1));
            to == x + destination[0] * (y + destination[1] * z) + 1
        }
        Rule::Tile if voxels(source) > voxels(destination) => (0..3).all(|axis| (at[axis] + destination[axis] - reached[axis]).is_multiple_of(destination[axis])),
        Rule::Tile => (0..3).all(|axis| reached[axis] % source[axis] == at[axis]),
    }
}

/// Every mix of longer, equal and shorter axes
#[test]
fn all_sizes_connect_the_right_voxels() {
    let size = |number: usize| [1 + number % 4, 1 + number / 4 % 4, 1 + number / 16];
    for rule in RULES {
        for (source, destination) in (0..64).flat_map(|source| (0..64).map(move |destination| (size(source), size(destination)))) {
            let (sources, destinations) = (source.iter().product::<usize>(), destination.iter().product::<usize>());
            let expected: BTreeSet<(usize, usize)> = (0..sources).flat_map(|from| (0..destinations).map(move |to| (from, to)))
                .filter(|(from, to)| connects(rule, *from, *to, source, destination))
                .collect();
            assert_eq!(pairs_of(&mapper(rule, source, destination)), expected, "{rule:?} from {source:?} to {destination:?}");
        }
    }
}

#[test]
fn every_neuron_of_a_voxel_connects_to_every_neuron_of_the_other() {
    for (rule, from, to) in [
        // Of 3 voxels in a row, the neurons of one are 3 apart
        (Rule::LastToFirst, vec![[2, 5]], vec![[0, 3, 6]]),
        (Rule::FirstToLast, vec![[0, 3]], vec![[2, 5, 8]]),
        (Rule::Sweeper, vec![[0, 3], [1, 4]], vec![[1, 4, 7], [2, 5, 8]]),
        (Rule::Tile, vec![[0, 3], [1, 4], [2, 5]], vec![[0, 3, 6], [1, 4, 7], [2, 5, 8]]),
    ] {
        let mapper = try_mapper::<Fiq>(rule, layout([3, 1, 1], 2), layout([3, 1, 1], 3)).unwrap();
        let expected = from.into_iter().zip(to)
            .flat_map(|(from, to)| from.into_iter().flat_map(move |from| to.map(|to| (from, to))))
            .collect();
        assert_eq!(pairs_of(&mapper), expected, "{rule:?}");
    }
}

/// Each of these only gets this many synapses by the number of neurons per voxel, or by the number of
/// voxels
#[test]
fn too_many_synapses_are_refused() {
    for rule in RULES {
        let refused = try_mapper::<Fiq>(rule, layout([2, 1, 1], 70_000), layout([2, 1, 1], 70_000));
        assert_eq!(refused.unwrap_err(), ConnectivityRuleMapperInitError::TooManySynapses, "{rule:?}");
    }
    let refused = try_mapper::<FeagiIndexQuantizationMini>(Rule::Tile, layout([200, 200, 1], 1), layout([100, 1, 1], 2));
    assert_eq!(refused.unwrap_err(), ConnectivityRuleMapperInitError::TooManySynapses);
}

/// Only looks at the corner voxels, not at all 4 billion
#[test]
fn huge_areas_connect_at_once() {
    let huge = [2000, 2000, 1000];
    let last = 2000 * 2000 * 1000 - 1;
    assert_eq!(pairs_of(&mapper(Rule::LastToFirst, huge, huge)), BTreeSet::from([(last, 0)]));
    assert_eq!(pairs_of(&mapper(Rule::FirstToLast, huge, huge)), BTreeSet::from([(0, last)]));
    assert_eq!(mapper(Rule::Sweeper, huge, huge).number_of_neuron_pairs().quant_to_usize(), last);
}

/// 2 to the 32 neuron pairs, which would wrap to none in 32 bits
#[test]
fn a_product_above_32_bits_is_refused_and_not_cut() {
    let refused = try_mapper::<Fiq>(Rule::Tile, layout([1, 1, 1], 65_536), layout([1, 1, 1], 65_536));
    assert_eq!(refused.unwrap_err(), ConnectivityRuleMapperInitError::TooManySynapses);
}
