//! The randomizer connectivity rule

use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationMini, FeagiIndexQuantizationStandard, FeagiIndexQuantizationSupah};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::randomizer::{ConnectivityRuleMapperRandomizer, ConnectivityRuleRandomizerParameters};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapper, ConnectivityRuleMapperInitError};
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::DimensionalCorticalAreaDimensions;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use std::collections::BTreeSet;

type Fiq = FeagiIndexQuantizationStandard;

/// What a seed connects between two areas
struct Drawn {
    seed: u64,
    source: [usize; 4],
    destination: [usize; 4],
    /// The destination voxel of each source neuron
    voxels: &'static [usize],
}

/// Made by running `randomizer_destination` of the old core, not by hand. Other results would wire saved
/// genomes anew
const OLD_CORE: [Drawn; 4] = [
    Drawn { seed: 0, source: [3, 2, 1, 1], destination: [5, 4, 3, 1], voxels: &[3, 34, 4, 48, 10, 4] },
    Drawn { seed: 7, source: [2, 1, 2, 2], destination: [5, 4, 3, 1], voxels: &[2, 56, 18, 4, 1, 9, 57, 23] },
    Drawn { seed: (1 << 53) - 1, source: [4, 1, 1, 1], destination: [100, 1, 70, 1], voxels: &[2812, 3990, 314, 2859] },
    Drawn { seed: u64::MAX, source: [1, 1, 1, 5], destination: [9, 9, 9, 1], voxels: &[317, 305, 526, 246, 126] },
];

/// XYZ, then neurons per voxel
fn layout<F: FeagiIndexQuantization>(dimensions: [usize; 4]) -> NeuronLayoutVoxel<F> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked(dimensions))
}

fn mapper(seed: u64, source: [usize; 4], destination: [usize; 4]) -> ConnectivityRuleMapperRandomizer<Fiq> {
    ConnectivityRuleMapperRandomizer::init_generator(layout(source), layout(destination), ConnectivityRuleRandomizerParameters { seed }).unwrap()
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
fn a_seed_always_gives_the_same_synapses_as_in_the_old_core() {
    for Drawn { seed, source, destination, voxels } in OLD_CORE {
        let expected: BTreeSet<(usize, usize)> = voxels.iter().copied().enumerate().collect();
        assert_eq!(pairs_of(&mapper(seed, source, destination)), expected, "seed {seed}");
    }
}

#[test]
fn another_seed_gives_other_synapses() {
    let of_seed = |seed| pairs_of(&mapper(seed, [8, 8, 1, 1], [16, 16, 1, 1]));
    assert_eq!(of_seed(1), of_seed(1));
    assert_ne!(of_seed(1), of_seed(2));
    // Both halves of the seed count
    assert_ne!(of_seed(1), of_seed(1 + (1 << 32)));
}

/// As in a memory area, which is a single voxel
#[test]
fn the_neurons_of_one_voxel_are_spread_evenly() {
    let mut hits = [0; 50];
    for (_, destination) in pairs_of(&mapper(3, [1, 1, 1, 10_000], [10, 5, 1, 1])) {
        hits[destination] += 1;
    }
    assert!(hits.iter().all(|hits| (120..280).contains(hits)), "not even: {hits:?}");
}

#[test]
fn a_source_neuron_connects_to_every_neuron_of_the_voxel_drawn_for_it() {
    // 4 x 3 voxels, so the neurons of a voxel are 12 apart
    let single = pairs_of(&mapper(11, [5, 1, 1, 2], [4, 3, 1, 1]));
    let expected = single.into_iter().flat_map(|(from, to)| [0, 1, 2].map(|place| (from, to + 12 * place))).collect();
    assert_eq!(pairs_of(&mapper(11, [5, 1, 1, 2], [4, 3, 1, 3])), expected);
}

#[test]
fn areas_without_voxels_connect_nothing() {
    for empty in [[0, 3, 3, 1], [3, 0, 3, 1], [3, 3, 0, 1]] {
        assert!(pairs_of(&mapper(1, empty, [2, 2, 2, 1])).is_empty());
        assert!(pairs_of(&mapper(1, [2, 2, 2, 1], empty)).is_empty());
    }
}

#[test]
fn too_many_synapses_are_refused() {
    let parameters = ConnectivityRuleRandomizerParameters { seed: 1 };
    let refused = ConnectivityRuleMapperRandomizer::<FeagiIndexQuantizationMini>::init_generator(layout([256, 1, 1, 1]), layout([1, 1, 1, 256]), parameters);
    assert_eq!(refused.unwrap_err(), ConnectivityRuleMapperInitError::TooManySynapses);
}

/// The hash takes 32 bits, so a longer side is refused rather than cut
#[test]
fn a_side_longer_than_the_hash_is_an_error() {
    let long = u32::MAX as usize + 1;
    let parameters = ConnectivityRuleRandomizerParameters { seed: 1 };
    let drawn = ConnectivityRuleMapperRandomizer::<FeagiIndexQuantizationSupah>::init_generator(layout([1, 1, 1, 1]), layout([long, 1, 1, 1]), parameters);
    assert_eq!(drawn.err(), Some(ConnectivityRuleMapperInitError::LengthAboveHash));
}
