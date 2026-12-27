use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::neuron_layout::NeuronLayoutParameters;
use crate::connectome_basis::quantization_levels::FeagiIndexQuantizationStandard;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_voxel::{ConnectivityRuleAllToVoxelParameters, ConnectivityRuleMapperAllToVoxel};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::first_to_last::ConnectivityRuleMapperFirstToLast;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::last_to_first::ConnectivityRuleMapperLastToFirst;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::known_list::{ConnectivityRuleKnownListParameters, ConnectivityRuleMapperKnownList};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::pattern::{
    ConnectivityRuleMapperPattern, ConnectivityRulePatternPair, ConnectivityRulePatternParameters, PatternElementValue,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::projector::ConnectivityRuleMapperProjector;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::rotator_z::ConnectivityRuleMapperRotatorZ;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::sweeper::ConnectivityRuleMapperSweeper;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::tile::ConnectivityRuleMapperTile;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::randomizer::{ConnectivityRuleMapperRandomizer, ConnectivityRuleRandomizerParameters};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::single_voxel_map::{
    ConnectivityRuleMapperSingleVoxelMap, ConnectivityRuleSingleVoxelMapParameters,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::vector::{
    ConnectivityRuleMapperVector, ConnectivityRuleVectorElement, ConnectivityRuleVectorParameters,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::voxel_to_all::{ConnectivityRuleMapperVoxelToAll, ConnectivityRuleVoxelToAllParameters};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::{CorticalAreaNeuronLocalIndex, DimensionalCorticalAreaDimensions};
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::basis::voxels::{CorticalAreaVoxelCoordinates, CorticalAreaVoxelLinearIndex};

type FIQ = FeagiIndexQuantizationStandard;

fn layout(dimensions: [usize; 4]) -> NeuronLayoutVoxel<FIQ> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked(dimensions))
}

/// Checks everything the burst engine's allocator relies on: the enum visits the same synapses as
/// the mapper, as many as it says there are, numbered in order, and all within both layouts
fn check<Mapper: ConnectivityRuleMapper<FIQ>>(parameters: Mapper::InitParameters, expected_synapses: usize) {
    let (source, destination) = (layout([2, 3, 1, 2]), layout([3, 2, 2, 1]));
    let source_neurons = source.get_number_neurons_to_allocate_for().quant_to_usize();
    let destination_neurons = destination.get_number_neurons_to_allocate_for().quant_to_usize();
    let mapper = Mapper::init_generator(source, destination, parameters).unwrap();
    let from_iter: Vec<_> = mapper.iter().collect();

    let mapper = mapper.into_enum();
    let mut visited = Vec::new();
    mapper.for_each_synapse(|synapse| visited.push(synapse));

    assert_eq!(visited, from_iter);
    assert_eq!(visited.len(), expected_synapses);
    assert_eq!(visited.len(), mapper.number_of_neuron_pairs().quant_to_usize());
    for (position, synapse) in visited.iter().enumerate() {
        assert_eq!(synapse.synapse_index.quant_to_usize(), position);
        assert!(synapse.source_neuron_index.quant_to_usize() < source_neurons);
        assert!(synapse.destination_neuron_index.quant_to_usize() < destination_neurons);
    }
}

#[test]
fn every_mapper_enum_visits_the_synapses_of_its_mapper() {
    let voxel = CorticalAreaVoxelCoordinates::new_from_usizes_unchecked;
    let neuron = CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked;
    let offset = CorticalAreaVoxelLinearIndex::quant_from_usize_unchecked;

    // 12 source neurons (2 per voxel), 12 destination neurons (1 per voxel)
    check::<ConnectivityRuleMapperAllToAll<FIQ>>((), 12 * 12);
    check::<ConnectivityRuleMapperAllToVoxel<FIQ>>(ConnectivityRuleAllToVoxelParameters(voxel([1, 1, 1])), 12);
    check::<ConnectivityRuleMapperVoxelToAll<FIQ>>(ConnectivityRuleVoxelToAllParameters(voxel([1, 2, 0])), 2 * 12);
    check::<ConnectivityRuleMapperSingleVoxelMap<FIQ>>(
        ConnectivityRuleSingleVoxelMapParameters { source: voxel([1, 2, 0]), destination: voxel([2, 1, 1]) },
        2,
    );
    // Pairs outside the layouts are skipped
    check::<ConnectivityRuleMapperKnownList<FIQ>>(
        ConnectivityRuleKnownListParameters(vec![(neuron(0), neuron(5)), (neuron(11), neuron(5)), (neuron(12), neuron(0))]),
        2,
    );
    // The 3 source voxels at x 1, each to the 3 destination voxels at z 1 and y 0. The second pair adds
    // nothing new
    check::<ConnectivityRuleMapperPattern<FIQ>>(
        ConnectivityRulePatternParameters(vec![
            ConnectivityRulePatternPair {
                source: [PatternElementValue::Number(1), PatternElementValue::Wildcard, PatternElementValue::Wildcard],
                destination: [PatternElementValue::Wildcard, PatternElementValue::Number(0), PatternElementValue::Number(1)],
            },
            ConnectivityRulePatternPair {
                source: [PatternElementValue::Number(1); 3],
                destination: [PatternElementValue::Number(0), PatternElementValue::Number(0), PatternElementValue::Number(1)],
            },
        ]),
        3 * 3 * 2,
    );
    // Of the 2x3 source voxels, all 2 fit along X (+1) and 2 fit along Y (-1)
    check::<ConnectivityRuleMapperVector<FIQ>>(
        ConnectivityRuleVectorParameters(vec![ConnectivityRuleVectorElement { x: (true, offset(1)), y: (false, offset(1)), z: (true, offset(0)) }]),
        2 * 2 * 2,
    );
    // X grows from 2 to 3, Y shrinks from 3 to 2, and Z grows from 1 to 2
    check::<ConnectivityRuleMapperProjector<FIQ>>((), 3 * 3 * 2 * 2);
    // One voxel for each of the source neurons
    check::<ConnectivityRuleMapperRandomizer<FIQ>>(ConnectivityRuleRandomizerParameters { seed: 1 }, 12);
    check::<ConnectivityRuleMapperLastToFirst<FIQ>>((), 2);
    check::<ConnectivityRuleMapperFirstToLast<FIQ>>((), 2);
    // All 6 source voxels have a next one, as the destination is longer along X
    check::<ConnectivityRuleMapperSweeper<FIQ>>((), 6 * 2);
    // The destination has more voxels, so each of its 12 is reached once
    check::<ConnectivityRuleMapperTile<FIQ>>((), 12 * 2);
    // Turned by 90 degrees to either side, all voxels end up above or below the destination, or right at its
    // edge. Of the latter, rounding keeps 2 inside
    check::<ConnectivityRuleMapperRotatorZ<FIQ>>((), 2 * 2);
}

/// As in the old core. An offset of 0 is the same whatever its sign
#[test]
fn a_vector_given_more_than_once_connects_once() {
    let vector = |[x, y, z]: [i32; 3], is_zero_positive: bool| {
        let axis = |value: i32| (value > 0 || (value == 0 && is_zero_positive), CorticalAreaVoxelLinearIndex::quant_from_usize_unchecked(value.unsigned_abs() as usize));
        ConnectivityRuleVectorElement { x: axis(x), y: axis(y), z: axis(z) }
    };
    let pairs = |vectors: Vec<ConnectivityRuleVectorElement<FIQ>>| {
        let mapper = ConnectivityRuleMapperVector::init_generator(layout([2, 3, 1, 2]), layout([3, 2, 2, 1]), ConnectivityRuleVectorParameters(vectors)).unwrap();
        let pairs: Vec<_> = mapper.iter().map(|synapse| (synapse.source_neuron_index, synapse.destination_neuron_index)).collect();
        assert_eq!(pairs.len(), mapper.number_of_neuron_pairs().quant_to_usize());
        (pairs, mapper.number_skipped_synapses())
    };
    let (a, b, c) = ([1, 0, 0], [0, -1, 0], [-1, 0, 0]);
    let distinct = pairs(vec![vector(a, true), vector(b, true), vector(c, true)]);
    assert!(!distinct.0.is_empty());
    // Those left keep their order, whichever of the repeats are dropped
    let repeated = vec![vector(a, true), vector(b, true), vector(a, false), vector(c, true), vector(b, false), vector(a, true), vector(c, false)];
    assert_eq!(pairs(repeated), distinct);
}
