//! Only calculated, as is what it tests. That a loaded brain really lies where the plan says is for the tests of loading

use super::connectome::{S3CorticalModelElement, S3TableAxonBundleElement, S3TableCorticalElement};
use super::memory_plan::S3MemoryItem::*;
use super::memory_plan::{
    S3ItemLayout, S3Layouts, S3MemoryItem, S3MemoryNeed, S3MemoryNeeds, S3MemoryPlan, S3PlanError, MEMORY_RULE, PIECE_ALIGNMENT,
};
use super::memory_sizes::{S3MemorySizes, S3ModelMemorySizes};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::connectome_basis::quantization_levels::{FeagiIndexQuantizationLegacy, FeagiIndexQuantizationLow};

/// Those of a firmware with 16 KB of instruction cache
const PIECES: [u32; 3] = [253_952, 49_168, 16_368];

const SMALL: S3MemorySizes = S3MemorySizes {
    cortical_areas: 40,
    exclusive_power_float_32: S3ModelMemorySizes {
        cortical_areas: 1,
        neurons_with_internal: 0,
        neurons_with_variance: 0,
    },
    feagi_legacy_32_bit: S3ModelMemorySizes {
        cortical_areas: 39,
        neurons_with_internal: 900,
        neurons_with_variance: 16,
    },
    neurons: 1200,
    neurons_with_shares: 64,
    spike_train_words: 500,
    blocks: 60,
    axon_bundles: 90,
    axon_bundle_parts: 110,
};

/// Too large for the first piece alone
const BIG: S3MemorySizes = S3MemorySizes {
    cortical_areas: 131,
    exclusive_power_float_32: SMALL.exclusive_power_float_32,
    feagi_legacy_32_bit: S3ModelMemorySizes {
        cortical_areas: 130,
        neurons_with_internal: 14_000,
        neurons_with_variance: 0,
    },
    neurons: 16_040,
    neurons_with_shares: 300,
    spike_train_words: 16_000,
    blocks: 560,
    axon_bundles: 260,
    axon_bundle_parts: 300,
};

//region What each memory rule says

type Places = [(S3MemoryItem, usize, u32); 12];

struct Rule {
    number: u32,
    /// Bytes and alignment
    layouts: [(S3MemoryItem, u32, u32); 12],
    /// The piece and the first byte in it, worked out by a separate program
    plans: [(S3MemorySizes, Places); 2],
}

/// A changed layout or plan gets a new entry with the next number. The old ones stay as they are
const RULES: [Rule; 1] = [Rule {
    number: 1,
    layouts: [
        (Potentials, 4, 4),
        (Sums, 4, 4),
        (CorticalAreas, 24, 4),
        (PowerAreas, 44, 4),
        (LegacyAreas, 208, 4),
        (LegacyRests, 4, 4),
        (LegacyThresholds, 4, 4),
        (Shares, 4, 4),
        (SpikeTrainWords, 4, 4),
        (Blocks, 12, 4),
        (AxonBundles, 16, 4),
        (AxonBundleParts, 8, 4),
    ],
    plans: [
        (
            SMALL,
            [
                (Potentials, 0, 249152),
                (Sums, 0, 244352),
                (CorticalAreas, 0, 243392),
                (PowerAreas, 0, 243348),
                (LegacyAreas, 0, 235236),
                (LegacyRests, 0, 231636),
                (LegacyThresholds, 0, 231572),
                (Shares, 0, 231316),
                (SpikeTrainWords, 0, 229316),
                (Blocks, 0, 228596),
                (AxonBundles, 0, 227156),
                (AxonBundleParts, 0, 226276),
            ],
        ),
        (
            BIG,
            [
                (Potentials, 0, 189792),
                (Sums, 0, 125632),
                (CorticalAreas, 1, 46024),
                (PowerAreas, 0, 125588),
                (LegacyAreas, 1, 18984),
                (LegacyRests, 0, 69588),
                (LegacyThresholds, 0, 69588),
                (Shares, 0, 68388),
                (SpikeTrainWords, 0, 4388),
                (Blocks, 1, 12264),
                (AxonBundles, 0, 228),
                (AxonBundleParts, 1, 9864),
            ],
        ),
    ],
}];

#[test]
fn a_changed_layout_or_plan_has_a_new_rule_number() {
    let rule = RULES.last().unwrap();
    assert_eq!(rule.number, MEMORY_RULE, "write down what the new rule says");
    let layouts = SMALL
        .needs_on_chip()
        .into_iter()
        .map(|need| (need.item, need.layout.bytes, need.layout.alignment));
    assert!(layouts.eq(rule.layouts), "the layouts changed, so the rule needs a new number");
    for (sizes, expected) in &rule.plans {
        let plan = S3MemoryPlan::new(&sizes.needs_on_chip(), &PIECES).unwrap();
        let places = plan.places().iter().map(|place| (place.item, place.piece, place.first_byte));
        assert!(places.eq(*expected), "the plan changed, so the rule needs a new number: {plan:?}");
    }
    for (before, after) in RULES.iter().zip(&RULES[1..]) {
        assert_eq!(before.number + 1, after.number);
        let is_same = before.layouts == after.layouts && before.plans.iter().zip(&after.plans).all(|(before, after)| before.1 == after.1);
        assert!(!is_same, "rule {} says the same as the one before", after.number);
    }
}

//endregion

fn numbers(item: S3MemoryItem, count: u32) -> S3MemoryNeed {
    S3MemoryNeed::new(item, count, S3ItemLayout::new(4, 4))
}

fn plan(needs: &[S3MemoryNeed], pieces: &[u32]) -> Result<Vec<(usize, u32)>, S3PlanError> {
    let needs: S3MemoryNeeds = needs.iter().copied().collect();
    let plan = S3MemoryPlan::new(&needs, pieces)?;
    Ok(plan.places().iter().map(|place| (place.piece, place.first_byte)).collect())
}

#[test]
fn the_needs_are_those_of_the_sizes() {
    let needs = BIG.needs_on_chip();
    let counts = needs.iter().map(|need| need.count);
    assert!(counts.eq([16_040, 16_040, 131, 1, 130, 14_000, 0, 300, 16_000, 560, 260, 300]));
    let for_vectors = needs.iter().filter(|need| need.is_for_vectors).map(|need| need.item);
    assert!(for_vectors.eq([Potentials, Sums]));
}

/// Loading asks for the sizes that hold where it runs, also with other indexes than the chip has
#[test]
fn needs_here_are_as_large_as_the_types() {
    let bytes = |needs: S3MemoryNeeds, item| needs.iter().find(|need| need.item == item).unwrap().layout.bytes as usize;
    let small = SMALL.needs::<FeagiIndexQuantizationLow>(S3Layouts::Here);
    assert_eq!(
        bytes(small.clone(), LegacyAreas),
        size_of::<S3CorticalModelElement<FeagiIndexQuantizationLow, NMFeagiLegacyQuantStandard32Bit>>()
    );
    let large = SMALL.needs::<FeagiIndexQuantizationLegacy>(S3Layouts::Here);
    assert_eq!(
        bytes(large.clone(), CorticalAreas),
        size_of::<S3TableCorticalElement<FeagiIndexQuantizationLegacy>>()
    );
    assert_eq!(
        bytes(large.clone(), AxonBundles),
        size_of::<S3TableAxonBundleElement<FeagiIndexQuantizationLegacy>>()
    );
    assert!(bytes(large, CorticalAreas) > bytes(small, CorticalAreas));
}

#[test]
fn each_array_goes_whole_into_the_first_piece_with_room() {
    // 80 bytes, then 48 and 40, of which only one still fits the first piece. The last goes where something is left
    let needs = [
        numbers(Shares, 10),
        numbers(SpikeTrainWords, 20),
        numbers(LegacyRests, 12),
        numbers(LegacyThresholds, 2),
    ];
    assert_eq!(plan(&needs, &[128, 48]), Ok(vec![(1, 8), (0, 48), (0, 0), (1, 0)]));
    // Equal ones in their order
    let equal = [numbers(Shares, 4), numbers(SpikeTrainWords, 4), numbers(LegacyRests, 4)];
    assert_eq!(plan(&equal, &[16, 16, 16]), Ok(vec![(0, 0), (1, 0), (2, 0)]));
    // What vectors use comes first, although it is smaller
    let vectors = S3MemoryNeed {
        is_for_vectors: true,
        ..numbers(Sums, 4)
    };
    assert_eq!(plan(&[numbers(Shares, 8), vectors], &[32, 32]), Ok(vec![(1, 0), (0, 16)]));
    // Nothing needs no room
    assert_eq!(plan(&[numbers(Shares, 4), numbers(LegacyRests, 0)], &[16]), Ok(vec![(0, 0), (0, 0)]));
}

#[test]
fn one_item_more_than_there_is_room_for_is_too_large() {
    let too_large = |needed, available, largest| Err(S3PlanError::TooLarge { needed, available, largest });
    assert_eq!(plan(&[numbers(Shares, 8)], &[32]), Ok(vec![(0, 0)]));
    assert_eq!(plan(&[numbers(Shares, 9)], &[32]), too_large(36, 32, Shares));
    // Enough in all, but in no piece
    assert_eq!(plan(&[numbers(Shares, 5), numbers(LegacyRests, 1)], &[16, 16]), too_large(24, 32, Shares));
    // What is behind the last multiple of 16 bytes isn't used
    assert_eq!(plan(&[numbers(Shares, 8)], &[47]), Ok(vec![(0, 0)]));
    assert_eq!(plan(&[numbers(Shares, 9)], &[47]), too_large(36, 32, Shares));
    assert_eq!(plan(&[numbers(Shares, 1)], &[]), too_large(4, 0, Shares));

    // The same for each kind of item of a whole brain, in as much memory as it needs
    for number in 0..12 {
        let mut needs = SMALL.needs_on_chip();
        let bytes: u32 = needs.iter().map(|need| need.count * need.layout.bytes).sum();
        let room = bytes.next_multiple_of(PIECE_ALIGNMENT);
        assert!(S3MemoryPlan::new(&needs, &[room]).is_ok());
        let alignment = if needs[number].is_for_vectors { PIECE_ALIGNMENT } else { 1 };
        let one_more = ((room - bytes) / needs[number].layout.bytes + 1).next_multiple_of(alignment);
        needs[number].count += one_more;
        let error = S3MemoryPlan::new(&needs, &[room]).err();
        assert!(
            matches!(error, Some(S3PlanError::TooLarge { needed, available, .. }) if needed > available),
            "{number}: {error:?}"
        );
    }
}

#[test]
fn what_cant_be_counted_is_too_large() {
    let most = u32::MAX;
    let too_many = Err(S3PlanError::TooLargeToCount);
    // More bytes than can be counted: in one array, and only in all together
    assert_eq!(plan(&[numbers(Shares, most / 4 + 1)], &[most]), too_many);
    assert_eq!(plan(&[numbers(Shares, 1 << 29), numbers(LegacyRests, 1 << 29)], &[most]), too_many);
    // Pieces that add up to more are no reason to refuse
    assert_eq!(plan(&[numbers(Shares, 1)], &[most, most]), Ok(vec![(0, most - 15 - 4)]));
    let error = plan(&[numbers(Shares, 1 << 29), numbers(LegacyRests, 1 << 28)], &[1 << 30, 1 << 29]);
    let all = S3PlanError::TooLarge {
        needed: 3 << 30,
        available: 3 << 29,
        largest: Shares,
    };
    assert_eq!(error, Err(all));
}

/// No item of this engine needs more than 4, so on the chip nothing is lost that way
#[test]
fn an_array_begins_at_a_multiple_of_its_alignment() {
    let wide = S3MemoryNeed::new(LegacyAreas, 2, S3ItemLayout::new(8, 8));
    assert_eq!(plan(&[numbers(Shares, 1), wide], &[32]), Ok(vec![(0, 28), (0, 8)]));
    // By their bytes alone the two would fit
    let wide = S3MemoryNeed::new(LegacyAreas, 1, S3ItemLayout::new(12, 8));
    let too_large = S3PlanError::TooLarge {
        needed: 16,
        available: 16,
        largest: LegacyAreas,
    };
    assert_eq!(plan(&[wide, numbers(Shares, 1)], &[16]), Err(too_large));

    let vectors = |item, count| S3MemoryNeed {
        is_for_vectors: true,
        ..numbers(item, count)
    };
    assert_eq!(
        plan(&[vectors(Potentials, 5)], &[64]),
        Err(S3PlanError::NotAligned(Potentials)),
        "half a group"
    );
    assert_eq!(plan(&[vectors(Potentials, 8), vectors(Sums, 8)], &[64]), Ok(vec![(0, 32), (0, 0)]));
}

/// Small numbers from a seed, so that many of them fit just so
#[test]
fn places_never_overlap_or_leave_their_piece() {
    let mut state = 1_u32;
    let mut random = |below: u32| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) % below
    };
    let (mut fit, mut too_large) = (0, 0);
    for case in 0..20_000 {
        let pieces = [random(240), random(80), random(40)].map(|units| units * PIECE_ALIGNMENT);
        let mut needs = SMALL.needs_on_chip();
        for need in &mut needs {
            need.count = match need.is_for_vectors {
                true => random(8) * 4,
                false => random(400 / need.layout.bytes),
            };
        }
        let plan = match S3MemoryPlan::new(&needs, &pieces) {
            Ok(plan) => plan,
            Err(S3PlanError::TooLarge { .. }) => {
                too_large += 1;
                continue;
            }
            Err(error) => panic!("case {case}: {error}"),
        };
        fit += 1;
        let mut taken = pieces.map(|bytes| vec![false; bytes as usize]);
        for (need, place) in needs.iter().zip(plan.places()) {
            assert_eq!((need.item, need.count), (place.item, place.count));
            assert!(!need.is_for_vectors || place.first_byte.is_multiple_of(PIECE_ALIGNMENT));
            let first = place.first_byte as usize;
            for byte in &mut taken[place.piece][first..first + (need.count * need.layout.bytes) as usize] {
                assert!(!core::mem::replace(byte, true), "case {case}: {:?} overlaps", need.item);
            }
        }
    }
    assert!(fit > 1000 && too_large > 1000, "{fit} fit, {too_large} are too large");
}
