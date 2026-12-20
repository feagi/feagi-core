//! The rotator (a built in function rule), against what the old core connected.
//!
//! None of these tests may compare with the sine of the standard library where a voxel ends up right
//! between two others, as that sine depends on the platform and the rule does not

use connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationMini, FeagiIndexQuantizationStandard};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::function::{ConnectivityFunction, ConnectivityRuleMapperFunction};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapper, ConnectivityRuleMapperInitError};
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::DimensionalCorticalAreaDimensions;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

type Fiq = FeagiIndexQuantizationStandard;

/// Source size, destination size, and for each source voxel the numbers of the destination voxels it
/// connects to. Voxels are numbered along X first, then Y, then Z
type OldCoreResult = ([usize; 3], [usize; 3], &'static [&'static [usize]]);

/// Made by running `syn_rotator_z` of the old core, not by hand. With 5 layers, 2 of them are turned by 45
/// degrees
const OLD_CORE: &[OldCoreResult] = &[
    ([5, 5, 1], [5, 5, 3], &[&[4, 25, 70], &[9, 26, 65], &[14, 27, 60], &[19, 28, 55], &[24, 29, 50], &[3, 30, 71], &[8, 31, 66], &[13, 32, 61], &[18, 33, 56], &[23, 34, 51], &[2, 35, 72], &[7, 36, 67], &[12, 37, 62], &[17, 38, 57], &[22, 39, 52], &[1, 40, 73], &[6, 41, 68], &[11, 42, 63], &[16, 43, 58], &[21, 44, 53], &[0, 45, 74], &[5, 46, 69], &[10, 47, 64], &[15, 48, 59], &[20, 49, 54]]),
    ([4, 4, 1], [4, 4, 5], &[&[3, 32, 76], &[7, 18, 33, 52, 72], &[11, 23, 34, 49, 68], &[15, 35, 64], &[2, 17, 36, 56, 77], &[6, 22, 37, 57, 73], &[10, 26, 38, 54, 69], &[14, 27, 39, 50, 65], &[1, 20, 40, 61, 78], &[5, 25, 41, 58, 74], &[9, 26, 42, 58, 70], &[13, 30, 43, 55, 66], &[0, 44, 79], &[4, 24, 45, 62, 75], &[8, 29, 46, 59, 71], &[12, 47, 67]]),
];

/// XYZ, then neurons per voxel
fn layout<F: FeagiIndexQuantization>([x, y, z]: [usize; 3], density: usize) -> NeuronLayoutVoxel<F> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([x, y, z, density]))
}

fn mapper_with_densities(source: ([usize; 3], usize), destination: ([usize; 3], usize)) -> ConnectivityRuleMapperFunction<Fiq> {
    ConnectivityRuleMapperFunction::init_generator(layout(source.0, source.1), layout(destination.0, destination.1), ConnectivityFunction::RotatorZ).unwrap()
}

fn mapper(source: [usize; 3], destination: [usize; 3]) -> ConnectivityRuleMapperFunction<Fiq> {
    mapper_with_densities((source, 1), (destination, 1))
}

/// The neuron index pairs of a mapper. Fails if the synapses are not numbered in order, if any is made
/// twice, or if the count is too high. One that is too low leaves synapses out, so compare the result!
fn pairs_of(mapper: &impl ConnectivityRuleMapper<Fiq>) -> BTreeSet<(usize, usize)> {
    let pairs: Vec<(usize, usize)> = mapper.iter().enumerate().map(|(position, synapse)| {
        assert_eq!(synapse.synapse_index.quant_to_usize(), position);
        (synapse.source_neuron_index.quant_to_usize(), synapse.destination_neuron_index.quant_to_usize())
    }).collect();
    let distinct: BTreeSet<(usize, usize)> = pairs.iter().copied().collect();
    assert_eq!(distinct.len(), pairs.len(), "a synapse was made twice");
    distinct
}

#[test]
fn voxels_connect_as_in_the_old_core() {
    for (source, destination, connected) in OLD_CORE {
        let expected: BTreeSet<(usize, usize)> = connected.iter().enumerate().flat_map(|(from, to)| to.iter().map(move |to| (from, *to))).collect();
        assert_eq!(pairs_of(&mapper(*source, *destination)), expected, "{source:?} to {destination:?}");
    }
}

/// The only 2 sizes that known genomes use. The number of synapses and a hash (FNV-1a) of them are from
/// the old core as it runs on macOS. In the first, many voxels end up right between two others. If this
/// fails on a platform or with a newer `libm`, genomes are wired differently there!
#[test]
fn sizes_used_by_genomes_keep_their_wiring() {
    for (destination, synapses, hash) in [([32, 32, 9], 8_312, 0x6612_38bb_77bb_2fb5), ([32, 32, 10], 9_184, 0x3c58_b11c_914e_6a45)] {
        let pairs = pairs_of(&mapper([32, 32, 1], destination));
        assert_eq!(pairs.len(), synapses, "onto {destination:?}");
        let found = pairs.iter().flat_map(|(from, to)| [*from as u64, *to as u64])
            .fold(0xcbf2_9ce4_8422_2325u64, |hash, value| (hash ^ value).wrapping_mul(0x100_0000_01b3));
        assert_eq!(found, hash, "onto {destination:?}");
    }
}

/// Works out where each voxel must be in another way, by its angle and distance from the center. Positions
/// this close to the middle of two voxels may go either way
#[test]
fn voxels_are_turned_around_the_center() {
    const CLOSE: f64 = 1e-9;
    let size = |number: usize| [1 + number % 5, 1 + number / 5];
    for (from, onto, layers) in (0..25).flat_map(|from| (0..25).flat_map(move |onto| (1..=6).map(move |layers| (size(from), size(onto), layers)))) {
        let mapper = mapper([from[0], from[1], 1], [onto[0], onto[1], layers]);
        let pairs = pairs_of(&mapper);
        let possible = from[0] * from[1] * layers;
        assert_eq!(mapper.number_skipped_synapses().quant_to_usize(), possible - pairs.len());

        let span = |length: usize| if length == 1 { 1.0 } else { (length - 1) as f64 };
        for voxel in 0..possible {
            let (x, y, layer) = (voxel % from[0], voxel / from[0] % from[1], voxel / (from[0] * from[1]));
            let center = onto.map(|length| span(length) / 2.0);
            let (right, down) = (x as f64 / span(from[0]) * span(onto[0]) - center[0], y as f64 / span(from[1]) * span(onto[1]) - center[1]);
            let turned_by = if layers == 1 { 0.0 } else { std::f64::consts::PI * (layer as f64 / (layers - 1) as f64 - 0.5) };
            let (angle, distance) = (down.atan2(right) - turned_by, right.hypot(down));
            let at = [center[0] + distance * angle.cos(), center[1] + distance * angle.sin()];

            let source_voxel = x + from[0] * y;
            let reached: Vec<[usize; 2]> = pairs.iter()
                .filter(|(source, destination)| *source == source_voxel && destination / (onto[0] * onto[1]) == layer)
                .map(|(_, destination)| [destination % onto[0], destination / onto[0] % onto[1]])
                .collect();
            let what = format!("({x}, {y}) of {from:?} in layer {layer} of {layers}, {onto:?}: at {at:?}, connected to {reached:?}");
            // How far it is inside of the area, where a voxel reaches half a position around itself
            let inside = (0..2).map(|axis| (at[axis] + 0.5).min(onto[axis] as f64 - 0.5 - at[axis])).fold(f64::INFINITY, f64::min);
            match reached.as_slice() {
                [] => assert!(inside < CLOSE, "{what}"),
                [to] => assert!((0..2).all(|axis| (to[axis] as f64 - at[axis]).abs() < 0.5 + CLOSE), "{what}"),
                _ => panic!("{what}"),
            }
        }
    }
}

#[test]
fn every_layer_of_the_source_connects_the_same() {
    let one = pairs_of(&mapper([4, 5, 1], [6, 3, 4]));
    let expected = (0..3).flat_map(|layer| one.iter().map(move |(from, to)| (from + 20 * layer, *to))).collect();
    let three = mapper([4, 5, 3], [6, 3, 4]);
    assert_eq!(pairs_of(&three), expected);
    assert_eq!(three.number_skipped_synapses().quant_to_usize(), (20 * 4 - one.len()) * 3);
}

#[test]
fn every_neuron_of_a_voxel_connects_to_every_neuron_of_the_other() {
    let (source, destination) = ([3, 4, 1], [4, 3, 3]);
    let voxels = pairs_of(&mapper(source, destination));
    let mapper = mapper_with_densities((source, 2), (destination, 3));
    // The neurons of a voxel are as far apart as their area has voxels
    let expected: BTreeSet<(usize, usize)> = voxels.iter()
        .flat_map(|(from, to)| (0..6).map(move |pair| (from + 12 * (pair % 2), to + 36 * (pair / 2))))
        .collect();
    assert_eq!(pairs_of(&mapper), expected);
    assert_eq!(mapper.number_skipped_synapses().quant_to_usize(), (12 * 3 - voxels.len()) * 6);
}

#[test]
fn too_many_synapses_are_refused() {
    let new = |source, destination| ConnectivityRuleMapperFunction::<FeagiIndexQuantizationMini>::init_generator(source, destination, ConnectivityFunction::RotatorZ);
    let fits = new(layout([60, 60, 1], 1), layout([60, 60, 18], 1)).unwrap().number_of_neuron_pairs().quant_to_usize();
    assert!((40_000..=65_535).contains(&fits), "{fits}");
    // Twice as many do not fit 16 bits, by neurons per voxel or by layers of the source
    for source in [layout([60, 60, 1], 2), layout([60, 60, 2], 1)] {
        assert_eq!(new(source, layout([60, 60, 18], 1)).unwrap_err(), ConnectivityRuleMapperInitError::TooManySynapses);
    }
}

/// Each of the 1000 layers has 4 million voxels to turn, which would take minutes. With 1000 source layers
/// that connect the same, the second is already too much
#[test]
fn counting_stops_once_there_are_too_many_synapses() {
    let start = Instant::now();
    let size = [2000, 2000, 1000];
    let refused = ConnectivityRuleMapperFunction::<Fiq>::init_generator(layout(size, 1), layout(size, 1), ConnectivityFunction::RotatorZ);
    assert_eq!(refused.unwrap_err(), ConnectivityRuleMapperInitError::TooManySynapses);
    assert!(start.elapsed() < Duration::from_secs(20), "took {:?}", start.elapsed());
}
