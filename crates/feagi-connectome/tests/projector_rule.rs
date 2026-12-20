//! The projector connectivity rule and its transposes

use connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationMini, FeagiIndexQuantizationStandard};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::projector::{ConnectivityRuleMapperProjector, ProjectorAxes};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::vector::{
    ConnectivityRuleMapperVector, ConnectivityRuleVectorElement, ConnectivityRuleVectorParameters,
};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapper, ConnectivityRuleMapperInitError};
use core::ops::Range;
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::DimensionalCorticalAreaDimensions;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::voxels::CorticalAreaVoxelLinearIndex;
use std::collections::BTreeSet;

type Fiq = FeagiIndexQuantizationStandard;

const ALL_AXES: [ProjectorAxes; 4] = [ProjectorAxes::Straight, ProjectorAxes::SwappedXY, ProjectorAxes::SwappedYZ, ProjectorAxes::SwappedXZ];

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

fn mapper(axes: ProjectorAxes, source: [usize; 4], destination: [usize; 4]) -> ConnectivityRuleMapperProjector<Fiq> {
    ConnectivityRuleMapperProjector::init_generator(layout(source), layout(destination), axes).unwrap()
}

/// The neuron index pairs of a mapper. Fails if the count is off, if the synapses are not numbered in
/// order, or if any is made twice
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
fn every_axis_is_scaled_the_same_way() {
    for (connected, destination_length) in ROWS {
        let expected: BTreeSet<(usize, usize)> = connected.iter().enumerate().flat_map(|(from, to)| to.clone().map(move |to| (from, to))).collect();
        for axis in 0..3 {
            let (mut source, mut destination) = ([1; 4], [1; 4]);
            source[axis] = connected.len();
            destination[axis] = *destination_length;
            assert_eq!(pairs_of(&mapper(ProjectorAxes::Straight, source, destination)), expected, "{} to {destination_length}, axis {axis}", connected.len());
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
    assert_eq!(pairs_of(&mapper(ProjectorAxes::Straight, [2, 3, 1, 1], [4, 1, 2, 1])), expected);
}

#[test]
fn equal_sizes_connect_each_voxel_to_the_same_one() {
    let size = [3, 4, 2, 2];
    let zero = || (true, CorticalAreaVoxelLinearIndex::quant_from_usize_unchecked(0));
    let vector = ConnectivityRuleVectorParameters(vec![ConnectivityRuleVectorElement { x: zero(), y: zero(), z: zero() }]);
    let vector = ConnectivityRuleMapperVector::<Fiq>::init_generator(layout(size), layout(size), vector).unwrap();
    assert_eq!(pairs_of(&mapper(ProjectorAxes::Straight, size, size)), pairs_of(&vector));
}

/// Swapping the axes of the source area itself, then projecting it straight, must give the same
#[test]
fn transposes_swap_the_axes_of_the_source() {
    for (axes, order) in [(ProjectorAxes::SwappedXY, [1, 0, 2]), (ProjectorAxes::SwappedYZ, [0, 2, 1]), (ProjectorAxes::SwappedXZ, [2, 1, 0])] {
        let (source, destination) = ([2, 3, 5], [4, 6, 3]);
        let swapped = order.map(|axis| source[axis]);
        let index = |position: [usize; 3], size: [usize; 3]| position[0] + size[0] * (position[1] + size[1] * position[2]);
        // Straight pairs of the swapped area, with their sources named as in the area before that
        let expected: BTreeSet<(usize, usize)> = pairs_of(&mapper(ProjectorAxes::Straight, [swapped[0], swapped[1], swapped[2], 1], [4, 6, 3, 1])).into_iter()
            .map(|(from, to)| {
                let position = [from % swapped[0], from / swapped[0] % swapped[1], from / swapped[0] / swapped[1]];
                (index(order.map(|axis| position[axis]), source), to)
            })
            .collect();
        assert_eq!(pairs_of(&mapper(axes, [2, 3, 5, 1], [destination[0], destination[1], destination[2], 1])), expected, "{axes:?}");
    }
}

/// Worked out by hand: a row along one axis becomes the same row along the other
#[test]
fn transposes_turn_a_row_to_the_other_axis() {
    for (axes, source, destination) in [
        (ProjectorAxes::SwappedXY, [4, 1, 1, 1], [1, 4, 1, 1]),
        (ProjectorAxes::SwappedXY, [1, 4, 1, 1], [4, 1, 1, 1]),
        (ProjectorAxes::SwappedYZ, [1, 4, 1, 1], [1, 1, 4, 1]),
        (ProjectorAxes::SwappedYZ, [1, 1, 4, 1], [1, 4, 1, 1]),
        (ProjectorAxes::SwappedXZ, [4, 1, 1, 1], [1, 1, 4, 1]),
        (ProjectorAxes::SwappedXZ, [1, 1, 4, 1], [4, 1, 1, 1]),
    ] {
        let expected = BTreeSet::from([(0, 0), (1, 1), (2, 2), (3, 3)]);
        assert_eq!(pairs_of(&mapper(axes, source, destination)), expected, "{axes:?} from {source:?}");
        // Without the swap, every voxel connects to every other
        assert_eq!(pairs_of(&mapper(ProjectorAxes::Straight, source, destination)).len(), 16);
    }
}

#[test]
fn every_neuron_of_a_voxel_connects_to_every_neuron_of_the_other() {
    // 2 voxels with 2 neurons each, onto 1 voxel with 3. The neurons of a voxel are a whole grid apart
    let expected = (0..4).flat_map(|from| (0..3).map(move |to| (from, to))).collect();
    assert_eq!(pairs_of(&mapper(ProjectorAxes::Straight, [2, 1, 1, 2], [1, 1, 1, 3])), expected);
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
            let connected = pairs_of(&mapper(ProjectorAxes::Straight, [source_length, 1, 1, 1], [destination_length, 1, 1, 1]));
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
    let growing = pairs_of(&mapper(ProjectorAxes::Straight, [7420, 1, 1, 1], [7421, 1, 1, 1]));
    assert_eq!((growing.len(), growing.last()), (7421, Some(&(7419, 7420))));

    let shrinking = mapper(ProjectorAxes::Straight, [8_857_190, 1, 1, 1], [8_857_010, 1, 1, 1]);
    assert_eq!(shrinking.number_of_neuron_pairs().quant_to_usize(), 8_857_190);
}

#[test]
fn an_axis_without_positions_connects_nothing() {
    for axes in ALL_AXES {
        for empty in [[0, 3, 3, 1], [3, 0, 3, 1], [3, 3, 0, 1]] {
            for (source, destination) in [(empty, [2, 4, 3, 1]), ([2, 4, 3, 1], empty), (empty, empty)] {
                assert!(pairs_of(&mapper(axes, source, destination)).is_empty(), "{axes:?} from {source:?} to {destination:?}");
            }
        }
    }
}

#[test]
fn too_many_synapses_are_refused() {
    for axes in ALL_AXES {
        // The large source axis goes to an axis of 1, and an axis of 1 to the large destination axis, so
        // every voxel connects to every other: 70,000 times 70,000
        let (source, destination) = match axes {
            ProjectorAxes::SwappedXY => ([70_000, 1, 1, 1], [70_000, 1, 1, 1]),
            _ => ([70_000, 1, 1, 1], [1, 70_000, 1, 1]),
        };
        let refused = ConnectivityRuleMapperProjector::<Fiq>::init_generator(layout(source), layout(destination), axes);
        assert_eq!(refused.unwrap_err(), ConnectivityRuleMapperInitError::TooManySynapses, "{axes:?}");
    }
    let refused = ConnectivityRuleMapperProjector::<FeagiIndexQuantizationMini>::init_generator(layout([256, 1, 1, 1]), layout([1, 256, 1, 1]), ProjectorAxes::Straight);
    assert_eq!(refused.unwrap_err(), ConnectivityRuleMapperInitError::TooManySynapses);
}
