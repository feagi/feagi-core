//! The pattern connectivity rule, against what each of its elements is documented to mean and
//! against what the old core connected

use connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationMini, FeagiIndexQuantizationStandard};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_voxel::{ConnectivityRuleAllToVoxelParameters, ConnectivityRuleMapperAllToVoxel};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::pattern::PatternElementValue::{self, *};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::pattern::{
    ConnectivityRuleMapperPattern, ConnectivityRulePatternPair, ConnectivityRulePatternParameters,
};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::single_voxel_map::{
    ConnectivityRuleMapperSingleVoxelMap, ConnectivityRuleSingleVoxelMapParameters,
};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::vector::{
    ConnectivityRuleMapperVector, ConnectivityRuleVectorElement, ConnectivityRuleVectorParameters,
};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::voxel_to_all::{ConnectivityRuleMapperVoxelToAll, ConnectivityRuleVoxelToAllParameters};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapper, ConnectivityRuleMapperInitError};
use feagi_basis::collections::spatial::writer::{SpatialIndexerWriterDecrementing, SpatialIndexerWriterIncrementing};
use feagi_basis::neurons::DimensionalCorticalAreaDimensions;
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use feagi_basis::voxels::{CorticalAreaVoxelCoordinates, CorticalAreaVoxelLinearIndex};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

type Fiq = FeagiIndexQuantizationStandard;
/// The source pattern and the destination pattern
type Pair = ([PatternElementValue; 3], [PatternElementValue; 3]);

/// XYZ, then neurons per voxel
fn layout<F: FeagiIndexQuantization>(dimensions: [usize; 4]) -> NeuronLayoutVoxel<F> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked(dimensions))
}

fn parameters(rule: &[Pair]) -> ConnectivityRulePatternParameters {
    ConnectivityRulePatternParameters(rule.iter().map(|&(source, destination)| ConnectivityRulePatternPair { source, destination }).collect())
}

fn mapper(rule: &[Pair], source: [usize; 4], destination: [usize; 4]) -> ConnectivityRuleMapperPattern<Fiq> {
    ConnectivityRuleMapperPattern::init_generator(layout(source), layout(destination), parameters(rule)).unwrap()
}

/// The neuron index pairs of a mapper. Fails if the count is off, if the synapses are not numbered in
/// order, or if any is made twice
fn pairs_of<F: FeagiIndexQuantization>(mapper: &impl ConnectivityRuleMapper<F>) -> BTreeSet<(usize, usize)> {
    let count = mapper.number_of_neuron_pairs().quant_to_usize();
    assert_eq!(mapper.iter().len(), count);
    let pairs: Vec<(usize, usize)> = mapper.iter().enumerate().map(|(position, synapse)| {
        assert_eq!(synapse.synapse_index.quant_to_usize(), position);
        (synapse.source_neuron_index.quant_to_usize(), synapse.destination_neuron_index.quant_to_usize())
    }).collect();
    assert_eq!(pairs.len(), count);
    let distinct: BTreeSet<(usize, usize)> = pairs.into_iter().collect();
    assert_eq!(distinct.len(), count, "a synapse was made twice");
    distinct
}

/// What the old core's rule documentation says, for one position on one axis. Written as a check per
/// position, unlike the rule, which works with ranges
fn connects(source_pattern: PatternElementValue, destination_pattern: PatternElementValue, source: i64, destination: i64) -> bool {
    let takes_part = match source_pattern {
        Number(number) => source == number.into(),
        NumberRange(first, last) => (first.into()..=last.into()).contains(&source),
        _ => true,
    };
    takes_part && match destination_pattern {
        Number(number) => destination == number.into(),
        Wildcard => true,
        SameAsSource => destination == source,
        NumberRange(first, last) => (first.into()..=last.into()).contains(&destination),
        ExceptSource => destination != source,
        AboveSource => destination > source,
        BelowSource => destination < source,
        AtOrAboveSource => destination >= source,
        AtOrBelowSource => destination <= source,
        SourceOffset(offset) => destination == source + i64::from(offset),
        SourceOffsetRange(first, last) => (first.into()..=last.into()).contains(&(destination - source)),
    }
}

/// Every neuron pair the documentation asks for, by trying them all
fn expected(rule: &[Pair], source: [usize; 4], destination: [usize; 4]) -> BTreeSet<(usize, usize)> {
    let position = |index: usize, size: [usize; 4]| {
        [index % size[0], index / size[0] % size[1], index / size[0] / size[1] % size[2]].map(|axis| axis as i64)
    };
    let (sources, destinations) = (source.iter().product::<usize>(), destination.iter().product::<usize>());
    (0..sources).flat_map(|from| (0..destinations).map(move |to| (from, to)))
        .filter(|&(from, to)| {
            let (from, to) = (position(from, source), position(to, destination));
            rule.iter().any(|(sources, destinations)| (0..3).all(|axis| connects(sources[axis], destinations[axis], from[axis], to[axis])))
        })
        .collect()
}

/// Every kind of element, with values inside, at the edge of and outside the areas used here
fn elements() -> Vec<PatternElementValue> {
    vec![
        Wildcard, SameAsSource, ExceptSource, AboveSource, BelowSource, AtOrAboveSource, AtOrBelowSource,
        Number(0), Number(2), Number(4), Number(9),
        NumberRange(0, 0), NumberRange(1, 3), NumberRange(3, 1), NumberRange(-2, 1), NumberRange(-5, -2), NumberRange(2, 50),
        SourceOffset(0), SourceOffset(1), SourceOffset(-1), SourceOffset(3), SourceOffset(-9),
        SourceOffsetRange(-1, 1), SourceOffsetRange(1, 3), SourceOffsetRange(1, -1), SourceOffsetRange(-5, -3), SourceOffsetRange(-3, -5), SourceOffsetRange(-9, 9),
    ]
}

//region What is connected

/// The positions (as digits) that the old core's own code connects the source positions 0 to 4 to, on
/// an axis of 5. Made by running its `match_patterns_batch`, not by hand
const OLD_CORE_ON_AN_AXIS_OF_5: &[(PatternElementValue, [&str; 5])] = &[
    (Wildcard, ["01234", "01234", "01234", "01234", "01234"]),
    (SameAsSource, ["0", "1", "2", "3", "4"]),
    (ExceptSource, ["1234", "0234", "0134", "0124", "0123"]),
    (Number(2), ["2", "2", "2", "2", "2"]),
    (Number(7), ["", "", "", "", ""]),
    (NumberRange(1, 3), ["123", "123", "123", "123", "123"]),
    (NumberRange(3, 9), ["34", "34", "34", "34", "34"]),
    (NumberRange(4, 1), ["", "", "", "", ""]),
    (AboveSource, ["1234", "234", "34", "4", ""]),
    (BelowSource, ["", "0", "01", "012", "0123"]),
    (AtOrAboveSource, ["01234", "1234", "234", "34", "4"]),
    (AtOrBelowSource, ["0", "01", "012", "0123", "01234"]),
    (SourceOffset(1), ["1", "2", "3", "4", ""]),
    (SourceOffset(-1), ["", "0", "1", "2", "3"]),
    (SourceOffset(-3), ["", "", "", "0", "1"]),
    (SourceOffsetRange(-1, 1), ["01", "012", "123", "234", "34"]),
    (SourceOffsetRange(1, 2), ["12", "23", "34", "4", ""]),
];

#[test]
fn elements_connect_what_they_did_in_the_old_core() {
    for (element, reached) in OLD_CORE_ON_AN_AXIS_OF_5 {
        let mapper = mapper(&[([Wildcard; 3], [*element, SameAsSource, SameAsSource])], [5, 1, 1, 1], [5, 1, 1, 1]);
        let expected: BTreeSet<(usize, usize)> = reached.iter().enumerate()
            .flat_map(|(source, reached)| reached.bytes().map(move |digit| (source, usize::from(digit - b'0'))))
            .collect();
        assert_eq!(pairs_of(&mapper), expected, "{element:?}");
    }
}

#[test]
fn every_element_works_on_both_sides_of_every_axis() {
    for axis in 0..3 {
        for (source_length, destination_length) in [(1, 1), (1, 4), (4, 1), (3, 5), (5, 3), (5, 5)] {
            let (mut source, mut destination) = ([2, 2, 2, 1], [2, 2, 2, 1]);
            source[axis] = source_length;
            destination[axis] = destination_length;
            for from in elements() {
                for to in elements() {
                    let mut pair = ([Wildcard; 3], [SameAsSource; 3]);
                    pair.0[axis] = from;
                    pair.1[axis] = to;
                    assert_eq!(pairs_of(&mapper(&[pair], source, destination)), expected(&[pair], source, destination), "{pair:?} from {source:?} to {destination:?}");
                }
            }
        }
    }
}

#[test]
fn overlapping_pairs_connect_each_voxel_once() {
    // Enough variety to reach every way ranges can overlap, and the same on every run
    let mut state: u32 = 1;
    let mut below = |limit: usize| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 16) as usize % limit
    };
    let elements = elements();
    let mut rules_with_overlaps = 0;
    for _ in 0..2000 {
        let rule: Vec<Pair> = (0..2 + below(5)).map(|_| {
            let mut pair = ([Wildcard; 3], [Wildcard; 3]);
            for element in pair.0.iter_mut().chain(pair.1.iter_mut()) {
                // Half of them from the first 7, which connect the most and so overlap more often
                let choices = if below(2) == 0 { 7 } else { elements.len() };
                *element = elements[below(choices)];
            }
            pair
        }).collect();
        let (source, destination) = ([1 + below(4), 1 + below(4), 1 + below(3), 1 + below(2)], [1 + below(4), 1 + below(4), 1 + below(3), 1 + below(2)]);
        let connected = pairs_of(&mapper(&rule, source, destination));
        assert_eq!(connected, expected(&rule, source, destination), "{rule:?} from {source:?} to {destination:?}");
        let separately: usize = rule.iter().map(|pair| mapper(&[*pair], source, destination).number_of_neuron_pairs().quant_to_usize()).sum();
        rules_with_overlaps += usize::from(separately > connected.len());
    }
    assert!(rules_with_overlaps > 200, "only {rules_with_overlaps} rules had pairs that overlap");
}

#[test]
fn repeated_pairs_change_nothing() {
    let pair = ([Wildcard; 3], [ExceptSource, SourceOffsetRange(-1, 1), Wildcard]);
    let once = pairs_of(&mapper(&[pair], [3, 3, 2, 1], [3, 3, 2, 1]));
    assert_eq!(pairs_of(&mapper(&[pair, pair, pair], [3, 3, 2, 1], [3, 3, 2, 1])), once);
}

#[test]
fn every_neuron_of_a_voxel_connects_to_every_neuron_of_the_other() {
    let mapper = mapper(&[([Number(1), Wildcard, Wildcard], [Number(0), Wildcard, Wildcard])], [2, 1, 1, 2], [2, 1, 1, 3]);
    // The neurons of a voxel are one whole grid of voxels (here 2) apart
    assert_eq!(pairs_of(&mapper), BTreeSet::from([(1, 0), (1, 2), (1, 4), (3, 0), (3, 2), (3, 4)]));
}

#[test]
fn the_order_of_neurons_in_an_area_is_followed() {
    let backwards = |size| NeuronLayoutVoxel::<Fiq>::new_with_writer::<SpatialIndexerWriterDecrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked(size));
    let rule = parameters(&[([Number(1), Number(0), Number(0)], [Number(0), Number(2), Number(0)])]);
    let mapper = ConnectivityRuleMapperPattern::init_generator(backwards([2, 3, 1, 1]), layout([2, 3, 1, 1]), rule).unwrap();
    assert_eq!(pairs_of(&mapper), BTreeSet::from([(3, 4)]));
}

//endregion

//region Where the old core was wrong

/// The old core connected position 0 to everything here, as it read the end below 0 as a position of
/// more than four billion
#[test]
fn relative_range_below_the_area_connects_nothing() {
    for range in [SourceOffsetRange(-5, -3), SourceOffsetRange(-3, -5)] {
        let mapper = mapper(&[([Number(0), Wildcard, Wildcard], [range, Wildcard, Wildcard])], [4, 1, 1, 1], [4, 1, 1, 1]);
        assert!(pairs_of(&mapper).is_empty());
    }
}

/// The old core overflowed on these
#[test]
fn extreme_numbers_neither_overflow_nor_connect_the_wrong_voxels() {
    let everything = BTreeSet::from([(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2), (2, 0), (2, 1), (2, 2)]);
    for (element, expected) in [
        (NumberRange(0, i32::MAX), everything.clone()),
        (NumberRange(i32::MIN, i32::MAX), everything.clone()),
        (SourceOffsetRange(i32::MIN, i32::MAX), everything),
        (SourceOffsetRange(i32::MAX, i32::MIN), BTreeSet::new()),
        (SourceOffset(i32::MAX), BTreeSet::new()),
        (SourceOffset(i32::MIN), BTreeSet::new()),
        (Number(i32::MAX), BTreeSet::new()),
    ] {
        let mapper = mapper(&[([Wildcard; 3], [element, Wildcard, Wildcard])], [3, 1, 1, 1], [3, 1, 1, 1]);
        assert_eq!(pairs_of(&mapper), expected, "{element:?}");
    }
}

//endregion

//region Refused

#[test]
fn negative_numbers_are_refused() {
    let good = ([Wildcard; 3], [Wildcard; 3]);
    for bad in [([Wildcard, Number(-1), Wildcard], [Wildcard; 3]), ([Wildcard; 3], [Wildcard, Wildcard, Number(i32::MIN)])] {
        let refused = ConnectivityRuleMapperPattern::<Fiq>::init_generator(layout([2, 2, 2, 1]), layout([2, 2, 2, 1]), parameters(&[good, bad]));
        assert_eq!(refused.unwrap_err(), ConnectivityRuleMapperInitError::NegativePosition);
    }
}

#[test]
fn too_many_synapses_are_refused() {
    let everything = ([Wildcard; 3], [Wildcard; 3]);
    for rule in [vec![everything], vec![everything, ([Wildcard; 3], [ExceptSource; 3])]] {
        // 4.9 billion, just too many for 32 bits
        let refused = ConnectivityRuleMapperPattern::<Fiq>::init_generator(layout([70_000, 1, 1, 1]), layout([70_000, 1, 1, 1]), parameters(&rule));
        assert_eq!(refused.unwrap_err(), ConnectivityRuleMapperInitError::TooManySynapses);
        // 65,536 voxel pairs, one too many for 16 bits. And with 4 neuron pairs for each of 16,384
        for (source, destination) in [([256, 1, 1, 1], [256, 1, 1, 1]), ([128, 1, 1, 2], [128, 1, 1, 2])] {
            let refused = ConnectivityRuleMapperPattern::<FeagiIndexQuantizationMini>::init_generator(layout(source), layout(destination), parameters(&rule));
            assert_eq!(refused.unwrap_err(), ConnectivityRuleMapperInitError::TooManySynapses);
        }
        let fits = ConnectivityRuleMapperPattern::<FeagiIndexQuantizationMini>::init_generator(layout([255, 1, 1, 1]), layout([257, 1, 1, 1]), parameters(&rule)).unwrap();
        assert_eq!(pairs_of(&fits).len(), 65_535);
    }
}

/// 4 billion source voxels with a million synapses each. Going through all of them would take minutes,
/// but the limit is passed after a few thousand
#[test]
fn counting_stops_once_there_are_too_many_synapses() {
    let rule = parameters(&[([Wildcard; 3], [Wildcard; 3]), ([Wildcard; 3], [ExceptSource; 3])]);
    let start = Instant::now();
    let refused = ConnectivityRuleMapperPattern::<Fiq>::init_generator(layout([2000, 2000, 1000, 1]), layout([1000, 1000, 1, 1]), rule);
    assert_eq!(refused.unwrap_err(), ConnectivityRuleMapperInitError::TooManySynapses);
    assert!(start.elapsed() < Duration::from_secs(10), "took {:?}", start.elapsed());
}

#[test]
fn no_pairs_connect_nothing() {
    let mapper = mapper(&[], [2, 2, 2, 1], [2, 2, 2, 1]);
    assert!(pairs_of(&mapper).is_empty());
    assert_eq!(mapper.number_skipped_synapses().quant_to_usize(), 0);
}

//endregion

//region Against the other rules

/// A pattern that says the same as a simpler rule connects the same neurons, and skips as many
#[test]
fn patterns_equal_the_simple_rules_they_stand_for() {
    let voxel = CorticalAreaVoxelCoordinates::new_from_usizes_unchecked;
    let offset = |value: i32| (value >= 0, CorticalAreaVoxelLinearIndex::quant_from_usize_unchecked(value.unsigned_abs() as usize));
    fn check<Mapper: ConnectivityRuleMapper<Fiq>>(pair: Pair, simple: Mapper::InitParameters) {
        let (source, destination) = ([3, 2, 2, 2], [2, 3, 2, 3]);
        let pattern = mapper(&[pair], source, destination);
        let simple = Mapper::init_generator(layout(source), layout(destination), simple).unwrap();
        assert_eq!(pairs_of(&pattern), pairs_of(&simple), "{pair:?}");
        assert_eq!(pattern.number_skipped_synapses(), simple.number_skipped_synapses(), "skipped by {pair:?}");
    }

    check::<ConnectivityRuleMapperAllToAll<Fiq>>(([Wildcard; 3], [Wildcard; 3]), ());
    // Inside the areas, and outside on one axis or on all
    for [x, y, z] in [[1, 1, 1], [1, 7, 1], [8, 8, 8]] {
        let (numbers, position) = ([x, y, z].map(Number), [x, y, z].map(|axis| axis as usize));
        check::<ConnectivityRuleMapperAllToVoxel<Fiq>>(([Wildcard; 3], numbers), ConnectivityRuleAllToVoxelParameters(voxel(position)));
        check::<ConnectivityRuleMapperVoxelToAll<Fiq>>((numbers, [Wildcard; 3]), ConnectivityRuleVoxelToAllParameters(voxel(position)));
        check::<ConnectivityRuleMapperSingleVoxelMap<Fiq>>(
            (numbers, [Number(0), Number(2), Number(1)]),
            ConnectivityRuleSingleVoxelMapParameters { source: voxel(position), destination: voxel([0, 2, 1]) },
        );
        check::<ConnectivityRuleMapperSingleVoxelMap<Fiq>>(
            ([Number(2), Number(0), Number(1)], numbers),
            ConnectivityRuleSingleVoxelMapParameters { source: voxel([2, 0, 1]), destination: voxel(position) },
        );
    }
    for [x, y, z] in [[0, 0, 0], [1, -1, 0], [-2, 1, 1], [5, 0, 0]] {
        let element = ConnectivityRuleVectorElement { x: offset(x), y: offset(y), z: offset(z) };
        check::<ConnectivityRuleMapperVector<Fiq>>(([Wildcard; 3], [x, y, z].map(SourceOffset)), ConnectivityRuleVectorParameters(vec![element]));
    }
}

/// Each pair counts what it skips itself, also if another pair connects or skips the same
#[test]
fn skipped_synapses_of_several_pairs_add_up() {
    let skipped = |rule: &[Pair], density| mapper(rule, [4, 1, 1, density], [4, 1, 1, density]).number_skipped_synapses().quant_to_usize();
    let one_up = ([Wildcard; 3], [SourceOffset(1), SameAsSource, SameAsSource]); // Skips the last voxel
    let nowhere = ([Number(9), Wildcard, Wildcard], [Wildcard; 3]); // Skips its 4 destinations
    let everything = ([Wildcard; 3], [Wildcard; 3]);
    assert_eq!(skipped(&[one_up], 1), 1);
    assert_eq!(skipped(&[nowhere], 1), 4);
    assert_eq!(skipped(&[one_up, nowhere, everything, one_up], 1), 6);
    assert_eq!(skipped(&[one_up, nowhere], 2), 5 * 4);

    // 300 * 300 do not fit 16 bits, so it says the most it can
    let mapper = ConnectivityRuleMapperPattern::<FeagiIndexQuantizationMini>::init_generator(layout([300, 1, 1, 1]), layout([1, 1, 1, 300]), parameters(&[([Wildcard; 3], [Number(1); 3])])).unwrap();
    assert_eq!(mapper.number_skipped_synapses().quant_to_usize(), usize::from(u16::MAX));
}

#[test]
fn ranges_that_reach_past_the_edge_skip_nothing() {
    for element in [Wildcard, ExceptSource, AboveSource, BelowSource, AtOrAboveSource, AtOrBelowSource, NumberRange(1, 50), SourceOffsetRange(-9, 9)] {
        let mapper = mapper(&[([Wildcard; 3], [element; 3])], [4, 3, 2, 1], [2, 3, 4, 1]);
        assert_eq!(mapper.number_skipped_synapses().quant_to_usize(), 0, "{element:?}");
    }
}

//endregion

/// Every pair overlaps all others, and together they cut the axis at every position. That is the most
/// work the rule can have per synapse. The limits only have to catch work that grows without reason, so
/// they are far from tight
#[test]
fn many_overlapping_pairs_finish_in_time() {
    let rule: Vec<Pair> = (0..2000).map(|index| ([Wildcard; 3], [Wildcard, NumberRange(0, index % 50), Wildcard])).collect();
    let start = Instant::now();
    let mapper = mapper(&rule, [5, 5, 5, 1], [5, 50, 5, 1]);
    assert!(start.elapsed() < Duration::from_secs(10), "constructing took {:?}", start.elapsed());

    let start = Instant::now();
    // As these are all distinct and inside the areas, they are every pair of the 125 source and 1250
    // destination neurons
    assert_eq!(pairs_of(&mapper).len(), 125 * 1250);
    assert!(start.elapsed() < Duration::from_secs(20), "iterating took {:?}", start.elapsed());
}
