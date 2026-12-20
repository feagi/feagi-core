//! The projector connectivity rule and its transposes

use connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationMini, FeagiIndexQuantizationStandard};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::projector::ConnectivityRuleMapperProjector;
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::transpose_xy::ConnectivityRuleMapperTransposeXY;
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::transpose_yz::ConnectivityRuleMapperTransposeYZ;
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::transpose_xz::ConnectivityRuleMapperTransposeXZ;
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::vector::{
    ConnectivityRuleMapperVector, ConnectivityRuleVectorElement, ConnectivityRuleVectorParameters,
};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapper, ConnectivityRuleMapperEnum, ConnectivityRuleMapperInitError};
use core::ops::Range;
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::DimensionalCorticalAreaDimensions;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::voxels::CorticalAreaVoxelLinearIndex;
use std::collections::BTreeSet;

type Fiq = FeagiIndexQuantizationStandard;

/// The rules tested here, so that a test can go through them
#[derive(Clone, Copy, Debug)]
enum Rule {
    Projector,
    TransposeXY,
    TransposeYZ,
    TransposeXZ,
}

fn try_mapper<F: FeagiIndexQuantization>(rule: Rule, source: NeuronLayoutVoxel<F>, destination: NeuronLayoutVoxel<F>) -> Result<ConnectivityRuleMapperEnum<F>, ConnectivityRuleMapperInitError> {
    Ok(match rule {
        Rule::Projector => ConnectivityRuleMapperProjector::init_generator(source, destination, ())?.into_enum(),
        Rule::TransposeXY => ConnectivityRuleMapperTransposeXY::init_generator(source, destination, ())?.into_enum(),
        Rule::TransposeYZ => ConnectivityRuleMapperTransposeYZ::init_generator(source, destination, ())?.into_enum(),
        Rule::TransposeXZ => ConnectivityRuleMapperTransposeXZ::init_generator(source, destination, ())?.into_enum(),
    })
}

const RULES: [Rule; 4] = [Rule::Projector, Rule::TransposeXY, Rule::TransposeYZ, Rule::TransposeXZ];

/// For areas of one row: the destination positions of each source position, and how many positions the
/// destination has. Made by running `syn_projector` of the old core, not by hand, apart from 14 to 16 and
/// back: the old core connects position 8 of 16 to position 6 of 14 there, as 32 bit floats round it down
const ROWS: &[(&[Range<usize>], usize)] = &[
    (&[0..1, 0..1, 1..2, 1..2], 2),
    (&[0..2, 2..4], 4),
    (&[0..1, 0..1, 1..2, 1..2, 2..3], 3),
    (&[0..2, 2..4, 4..5], 5),
    (&[0..1, 0..1, 0..1, 0..1, 0..1, 0..1, 0..1], 1),
    (&[0..4, 4..7], 7),
    (&[0..2, 2..3, 3..4, 4..5, 5..6, 6..7, 7..8, 8..10, 10..11, 11..12, 12..13, 13..14, 14..15, 15..16], 16),
    (&[0..1, 0..1, 1..2, 2..3, 3..4, 4..5, 5..6, 6..7, 7..8, 7..8, 8..9, 9..10, 10..11, 11..12, 12..13, 13..14], 14),
    (&[0..1, 0..1, 0..1, 1..2, 1..2, 2..3, 2..3, 3..4, 3..4, 3..4, 4..5, 4..5, 5..6, 5..6, 6..7, 6..7, 6..7, 7..8, 7..8, 8..9, 8..9, 9..10, 9..10, 9..10, 10..11, 10..11, 11..12, 11..12], 12),
];

/// XYZ, then neurons per voxel
fn layout<F: FeagiIndexQuantization>(dimensions: [usize; 4]) -> NeuronLayoutVoxel<F> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked(dimensions))
}

fn mapper(rule: Rule, source: [usize; 4], destination: [usize; 4]) -> ConnectivityRuleMapperEnum<Fiq> {
    try_mapper(rule, layout(source), layout(destination)).unwrap()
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
fn every_axis_is_scaled_the_same_way() {
    for (connected, destination_length) in ROWS {
        let expected: BTreeSet<(usize, usize)> = connected.iter().enumerate().flat_map(|(from, to)| to.clone().map(move |to| (from, to))).collect();
        for axis in 0..3 {
            let (mut source, mut destination) = ([1; 4], [1; 4]);
            source[axis] = connected.len();
            destination[axis] = *destination_length;
            assert_eq!(pairs_of(&mapper(Rule::Projector, source, destination)), expected, "{} to {destination_length}, axis {axis}", connected.len());
        }
    }
}

/// A source of 2x3x1 voxels onto 4x1x2, with X twice as long, all of Y together, and Z repeated
#[test]
fn axes_are_scaled_independently_of_each_other() {
    let expected: BTreeSet<(usize, usize)> = (0..6).flat_map(|from| {
        let x = from % 2;
        [0, 1].into_iter().flat_map(move |z| [2 * x, 2 * x + 1].map(|to_x| (from, to_x + 4 * z)))
    }).collect();
    assert_eq!(pairs_of(&mapper(Rule::Projector, [2, 3, 1, 1], [4, 1, 2, 1])), expected);
}

#[test]
fn equal_sizes_connect_each_voxel_to_the_same_one() {
    let size = [3, 4, 2, 2];
    let zero = || (true, CorticalAreaVoxelLinearIndex::quant_from_usize_unchecked(0));
    let vector = ConnectivityRuleVectorParameters(vec![ConnectivityRuleVectorElement { x: zero(), y: zero(), z: zero() }]);
    let vector = ConnectivityRuleMapperVector::<Fiq>::init_generator(layout(size), layout(size), vector).unwrap();
    assert_eq!(pairs_of(&mapper(Rule::Projector, size, size)), pairs_of(&vector.into_enum()));
}

/// Swapping the axes of the source area itself, then projecting it straight, must give the same
#[test]
fn transposes_swap_the_axes_of_the_source() {
    for (rule, order) in [(Rule::TransposeXY, [1, 0, 2]), (Rule::TransposeYZ, [0, 2, 1]), (Rule::TransposeXZ, [2, 1, 0])] {
        let (source, destination) = ([2, 3, 5], [4, 6, 3]);
        let swapped = order.map(|axis| source[axis]);
        let index = |position: [usize; 3], size: [usize; 3]| position[0] + size[0] * (position[1] + size[1] * position[2]);
        // Straight pairs of the swapped area, with their sources named as in the area before that
        let expected: BTreeSet<(usize, usize)> = pairs_of(&mapper(Rule::Projector, [swapped[0], swapped[1], swapped[2], 1], [4, 6, 3, 1])).into_iter()
            .map(|(from, to)| {
                let position = [from % swapped[0], from / swapped[0] % swapped[1], from / swapped[0] / swapped[1]];
                (index(order.map(|axis| position[axis]), source), to)
            })
            .collect();
        assert_eq!(pairs_of(&mapper(rule, [2, 3, 5, 1], [destination[0], destination[1], destination[2], 1])), expected, "{rule:?}");
    }
}

/// Worked out by hand: a row along one axis becomes the same row along the other
#[test]
fn transposes_turn_a_row_to_the_other_axis() {
    for (rule, source, destination) in [
        (Rule::TransposeXY, [4, 1, 1, 1], [1, 4, 1, 1]),
        (Rule::TransposeXY, [1, 4, 1, 1], [4, 1, 1, 1]),
        (Rule::TransposeYZ, [1, 4, 1, 1], [1, 1, 4, 1]),
        (Rule::TransposeYZ, [1, 1, 4, 1], [1, 4, 1, 1]),
        (Rule::TransposeXZ, [4, 1, 1, 1], [1, 1, 4, 1]),
        (Rule::TransposeXZ, [1, 1, 4, 1], [4, 1, 1, 1]),
    ] {
        let expected = BTreeSet::from([(0, 0), (1, 1), (2, 2), (3, 3)]);
        assert_eq!(pairs_of(&mapper(rule, source, destination)), expected, "{rule:?} from {source:?}");
        // Without the swap, every voxel connects to every other
        assert_eq!(pairs_of(&mapper(Rule::Projector, source, destination)).len(), 16);
    }
}

#[test]
fn every_neuron_of_a_voxel_connects_to_every_neuron_of_the_other() {
    // 2 voxels with 2 neurons each, onto 1 voxel with 3. The neurons of a voxel are a whole grid apart
    let expected = (0..4).flat_map(|from| (0..3).map(move |to| (from, to))).collect();
    assert_eq!(pairs_of(&mapper(Rule::Projector, [2, 1, 1, 2], [1, 1, 1, 3])), expected);
}

/// Straight from the definition: each position of the longer axis belongs to its position times the
/// shorter length, divided by the longer one, rounded down
#[test]
fn every_position_of_the_longer_axis_is_connected_once() {
    for source_length in 1..=40 {
        for destination_length in 1..=40 {
            let expected: BTreeSet<(usize, usize)> = if source_length >= destination_length {
                (0..source_length).map(|from| (from, from * destination_length / source_length)).collect()
            } else {
                (0..destination_length).map(|to| (to * source_length / destination_length, to)).collect()
            };
            let connected = pairs_of(&mapper(Rule::Projector, [source_length, 1, 1, 1], [destination_length, 1, 1, 1]));
            assert_eq!(connected, expected, "{source_length} to {destination_length}");
            // No position of the shorter axis is left out
            let (sources, destinations): (BTreeSet<usize>, BTreeSet<usize>) = connected.into_iter().unzip();
            assert_eq!((sources.len(), destinations.len()), (source_length, destination_length));
        }
    }
}

/// Sizes where 32 bit floats would lose the last position, as they did in the old core
#[test]
fn no_position_is_lost_between_large_areas_of_almost_the_same_size() {
    let growing = pairs_of(&mapper(Rule::Projector, [7420, 1, 1, 1], [7421, 1, 1, 1]));
    assert_eq!((growing.len(), growing.last()), (7421, Some(&(7419, 7420))));

    let shrinking = mapper(Rule::Projector, [8_857_190, 1, 1, 1], [8_857_010, 1, 1, 1]);
    assert_eq!(shrinking.number_of_neuron_pairs().quant_to_usize(), 8_857_190);
}

#[test]
fn an_axis_without_positions_connects_nothing() {
    for rule in RULES {
        for empty in [[0, 3, 3, 1], [3, 0, 3, 1], [3, 3, 0, 1]] {
            for (source, destination) in [(empty, [2, 4, 3, 1]), ([2, 4, 3, 1], empty), (empty, empty)] {
                assert!(pairs_of(&mapper(rule, source, destination)).is_empty(), "{rule:?} from {source:?} to {destination:?}");
            }
        }
    }
}

#[test]
fn too_many_synapses_are_refused() {
    for rule in RULES {
        // The large source axis goes to an axis of 1, and an axis of 1 to the large destination axis, so
        // every voxel connects to every other: 70,000 times 70,000
        let (source, destination) = match rule {
            Rule::TransposeXY => ([70_000, 1, 1, 1], [70_000, 1, 1, 1]),
            _ => ([70_000, 1, 1, 1], [1, 70_000, 1, 1]),
        };
        let refused = try_mapper::<Fiq>(rule, layout(source), layout(destination));
        assert_eq!(refused.unwrap_err(), ConnectivityRuleMapperInitError::TooManySynapses, "{rule:?}");
    }
    let refused = try_mapper::<FeagiIndexQuantizationMini>(Rule::Projector, layout([256, 1, 1, 1]), layout([1, 256, 1, 1]));
    assert_eq!(refused.unwrap_err(), ConnectivityRuleMapperInitError::TooManySynapses);
}
