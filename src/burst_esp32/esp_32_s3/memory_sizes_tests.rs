//! What a brain needs is counted from settings alone here, and compared with the arrays of a filled brain and the bytes of a saved one

use super::connectome::*;
use super::memory_sizes::{S3ListSizes, S3MemorySizes, S3ModelMemorySizes, S3SizeError};
use super::neuron_model_dynamics::feagi_legacy::LegacyAreaMemory;
use super::on_computer::S3ConnectomeFiller;
use super::saved_brains_tests::{brain, legacy, power, save};
use super::saving::SavedModelElement;
use super::synapse_dynamics::S3Row;
use super::test_brains::add_area;
use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::{NeurogenesisMethod, NeurogenesisStorageOrGenerator};
use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::quant_float_32::NMExclusivePowerQuantFloat32;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantKind;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::{NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use crate::connectome_basis::neuron_models::neuron_models::{NMEnum, NMKind};
use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationLegacy, FeagiIndexQuantizationLow};
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::{SMV2VMultiplierDataAxonBundleProperties, V2VMultiplier};
use crate::basis::collections::spatial::writer::SpatialIndexerWriterDecrementing;
use crate::basis::neurons::{CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use serde::Serialize;

type Fiq = FeagiIndexQuantizationLow;
type Power = NMExclusivePowerQuantFloat32;
type Legacy = NMFeagiLegacyQuantStandard32Bit;
type LegacyProperties = NMFeagiLegacyDataCorticalProperties<Legacy>;

const NOTHING: LegacyAreaMemory = LegacyAreaMemory {
    spike_train_words_per_neuron: 0,
    has_rests: false,
    has_own_thresholds: false,
};
const EVERYTHING: LegacyAreaMemory = LegacyAreaMemory {
    spike_train_words_per_neuron: 3,
    has_rests: true,
    has_own_thresholds: true,
};

fn properties_of(area: &NMEnum<NMNeurogenesisStorageOrGeneratorTag<Fiq>>) -> LegacyProperties {
    match area {
        NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(area))) => {
            area.copy_editable_cortical_properties().cortical_properties
        }
        _ => unreachable!("not an area of the legacy model"),
    }
}

fn legacy_memory(properties: &LegacyProperties, is_any_resting: bool, has_own_values: bool) -> Result<LegacyAreaMemory, S3SizeError> {
    <Legacy as S3NeuronModel<Fiq>>::area_memory(properties, is_any_resting, has_own_values)
}

fn with(change: impl FnOnce(&mut S3MemorySizes)) -> S3MemorySizes {
    let mut sizes = S3MemorySizes::default();
    change(&mut sizes);
    sizes
}

/// Each kind for itself, worked out by hand
#[test]
fn an_area_takes_whole_groups_and_blocks_and_only_what_it_needs() {
    for (neurons, places, blocks) in [(1, 4, 1), (4, 4, 1), (5, 8, 1), (32, 32, 1), (33, 36, 2), (100, 100, 4)] {
        let bare = with(|sizes| sizes.add_areas::<Fiq, Legacy>(1, neurons, false, &NOTHING).unwrap());
        let expected = with(|sizes| {
            (sizes.cortical_areas, sizes.feagi_legacy_32_bit.cortical_areas) = (1, 1);
            (sizes.neurons, sizes.blocks) = (places, blocks);
        });
        assert_eq!(bare, expected, "{neurons}");

        let full = with(|sizes| sizes.add_areas::<Fiq, Legacy>(1, neurons, true, &EVERYTHING).unwrap());
        let expected = S3MemorySizes {
            neurons_with_shares: neurons,
            spike_train_words: 3 * neurons,
            feagi_legacy_32_bit: S3ModelMemorySizes {
                cortical_areas: 1,
                neurons_with_internal: neurons,
                neurons_with_variance: neurons,
            },
            ..expected
        };
        assert_eq!(full, expected, "{neurons}");

        let power = with(|sizes| sizes.add_areas::<Fiq, Power>(1, neurons, false, &()).unwrap());
        let expected = with(|sizes| {
            (sizes.cortical_areas, sizes.exclusive_power_float_32.cortical_areas) = (1, 1);
            (sizes.neurons, sizes.blocks) = (places, blocks);
        });
        assert_eq!(power, expected, "{neurons}");
    }
}

#[test]
fn areas_and_mappings_that_are_alike_count_as_one_after_another() {
    let together = with(|sizes| {
        sizes.add_areas::<Fiq, Legacy>(3, 37, true, &EVERYTHING).unwrap();
        sizes.add_mappings(5, 2).unwrap();
    });
    let one_by_one = with(|sizes| {
        (0..3).for_each(|_| sizes.add_areas::<Fiq, Legacy>(1, 37, true, &EVERYTHING).unwrap());
        (0..5).for_each(|_| sizes.add_mappings(1, 2).unwrap());
    });
    assert_eq!(together, one_by_one);
    assert_eq!((together.axon_bundles, together.axon_bundle_parts), (5, 10));
}

/// Only the settings are looked at, and what the filler made of the same areas says if that was right
#[test]
fn settings_alone_give_what_a_filled_brain_needs() {
    let areas = [(0.25, true), (0.0, true), (0.0, false)].map(|(increment, accumulates)| legacy(increment, accumulates));
    let mut filler = S3ConnectomeFiller::<Fiq>::default();
    let mut sizes = S3MemorySizes::default();
    add_area(&mut filler, 0, &power()).unwrap();
    sizes.add_areas::<Fiq, Power>(1, 35, false, &()).unwrap();
    for (index, area) in areas.iter().enumerate() {
        add_area(&mut filler, index + 1, area).unwrap();
        let memory = legacy_memory(&properties_of(area), false, index == 0).unwrap();
        sizes.add_areas::<Fiq, Legacy>(1, 35, true, &memory).unwrap();
    }
    assert_eq!(sizes, filler.memory_sizes());
    assert_eq!(sizes, filler.finish().unwrap().memory_sizes());
}

#[test]
fn what_an_area_needs_follows_from_its_settings() {
    let area = properties_of(&legacy(0.0, true));
    // Rests for a burst after each fire, and looks back at 2 fires, 2 bursts apart
    let memory = legacy_memory(&area, false, false).unwrap();
    assert_eq!(
        (memory.spike_train_words_per_neuron, memory.has_rests, memory.has_own_thresholds),
        (1, true, false)
    );

    let without_pauses = LegacyProperties {
        refractory_period: Period::new(0.0),
        snooze_period: Period::new(0.0),
        consecutive_fire_count_max: 0,
        ..area.clone()
    };
    assert_eq!(legacy_memory(&without_pauses, false, false), Ok(NOTHING));
    // Neurons in the middle of a rest need a place for it, although none will rest again
    assert!(legacy_memory(&without_pauses, true, false).unwrap().has_rests);
    assert!(legacy_memory(&without_pauses, false, true).unwrap().has_own_thresholds);

    let many = |fires| LegacyProperties {
        consecutive_fire_count_max: fires,
        ..without_pauses.clone()
    };
    for (fires, words) in [(1, 1), (32, 1), (33, 2), (64, 2), (65, 3)] {
        let memory = legacy_memory(&many(fires), false, false).unwrap();
        assert_eq!(memory.spike_train_words_per_neuron, words, "{fires}");
    }

    let constant_leak = LegacyProperties {
        constant_leak: CorticalAreaNeuronPotential::new(1.0),
        ..area
    };
    assert_eq!(legacy_memory(&constant_leak, false, false), Err(S3SizeError::UnsupportedSettings));
}

#[test]
fn what_cant_be_counted_is_refused_and_changes_nothing() {
    let before = with(|sizes| {
        sizes.add_areas::<Fiq, Legacy>(2, 9, true, &EVERYTHING).unwrap();
        sizes.add_mappings(3, 4).unwrap();
    });
    let most = u32::MAX;
    let words = |words| LegacyAreaMemory {
        spike_train_words_per_neuron: words,
        ..NOTHING
    };
    for (case, (areas, neurons, each)) in [
        (most, 1, NOTHING),
        (1, most, NOTHING),
        (1, most - 7, NOTHING),
        (1 << 16, 1 << 16, NOTHING),
        (1, 1 << 16, words(1 << 16)),
        (1, 1, words(most - 53)),
        (1 << 16, 4, words(1 << 14)),
    ]
    .into_iter()
    .enumerate()
    {
        let mut sizes = before;
        assert_eq!(
            sizes.add_areas::<Fiq, Legacy>(areas, neurons, false, &each),
            Err(S3SizeError::TooLarge),
            "case {case}"
        );
        assert_eq!(sizes, before, "case {case}");
    }
    let mut sizes = before;
    assert_eq!(
        sizes.add_areas::<Fiq, Legacy>(1, 1, false, &words(most - 54)),
        Ok(()),
        "the most there can be"
    );
    assert_eq!(sizes.spike_train_words, most);

    let mut sizes = before;
    for (mappings, parts) in [(most, 0), (1 << 16, 1 << 16), (1, most - 11)] {
        assert_eq!(sizes.add_mappings(mappings, parts), Err(S3SizeError::TooLarge));
        assert_eq!(sizes, before);
    }
    let mut lists = S3ListSizes::default();
    lists.add_lists(7, most).unwrap();
    let before = lists;
    assert_eq!(lists.add_lists(1, 1), Err(S3SizeError::TooLarge));
    assert_eq!(lists.add_lists(most, 0), Err(S3SizeError::TooLarge));
    assert_eq!(lists, before);
}

#[test]
fn lists_are_counted_as_a_filled_brain_has_them() {
    let brain = brain();
    let mut lists = S3ListSizes::default();
    let bundles = &brain.axon_bundles;
    for bundle in bundles.table_axon_bundle.iter() {
        let sources = brain.neurons.table_cortical.get(bundle.source).unwrap().neurons();
        for part in &bundles.parts[bundle.parts()] {
            match part {
                S3SynapsesShape::OneToOne => {}
                S3SynapsesShape::Rows(_) => lists.add_rows(sources as u32).unwrap(),
                S3SynapsesShape::Lists(first) => {
                    let starts = &bundles.list_starts.store()[first.quant_to_usize()..];
                    let synapses = starts[sources].quant_to_usize() - starts[0].quant_to_usize();
                    lists.add_lists(sources as u32, synapses as u32).unwrap();
                }
            }
        }
    }
    assert!(lists.rows > 0 && lists.list_starts > 0);
    assert_eq!(lists, brain.list_sizes());
}

#[test]
fn a_saved_brain_is_never_longer_than_it_is_said_to_be() {
    let brain = brain();
    let (saved, most) = (
        save(&brain).len() as u32,
        brain.memory_sizes().saved_bytes_at_most::<Fiq>(&brain.list_sizes()).unwrap(),
    );
    assert!(saved <= most && most < 2 * saved, "{saved} of at most {most}");
    let lists = S3ListSizes {
        list_destinations: u32::MAX,
        ..brain.list_sizes()
    };
    assert_eq!(brain.memory_sizes().saved_bytes_at_most::<Fiq>(&lists), Err(S3SizeError::TooLarge));
}

/// One of each kind with the largest numbers there can be takes exactly what is counted for it
fn largest_items<FIQ: FeagiIndexQuantization>() {
    fn most<I: QuantizedUnsignedIntegerTrait>() -> I {
        I::quant_from_usize_unchecked(I::QUANT_MAX_USIZE)
    }
    fn saved(value: impl Serialize) -> u32 {
        postcard::to_slice(&value, &mut [0; 512]).unwrap().len() as u32
    }
    let bytes_for = |change: fn(&mut S3MemorySizes)| {
        let of = |sizes: S3MemorySizes| sizes.saved_bytes_at_most::<FIQ>(&S3ListSizes::default()).unwrap();
        of(with(change)) - of(S3MemorySizes::default())
    };

    let area = S3TableCorticalElement::<FIQ> {
        neuron_model: NMKind::ExclusivePower(NMExclusivePowerQuantKind::Float32(NMExclusivePowerQuantFloat32)),
        model_cortical_index: most(),
        number_neurons: most(),
        first_engine_neuron: most(),
        first_potential: most(),
        first_block: most(),
        first_spike_train_word: most(),
        spike_train_words_per_neuron: most(),
        first_share: Some(most()),
    };
    assert_eq!(bytes_for(|sizes| sizes.cortical_areas = 1), saved(area));

    // A layout can't have all 4 sides as long as one could be, so those of length 1 lack what a long one takes more
    let layout = || {
        let sides = [FIQ::NeuronIndexCountQuant::QUANT_MAX_USIZE, 1, 1, 1];
        NeuronLayoutVoxel::<FIQ>::new_with_writer::<SpatialIndexerWriterDecrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked(
            sides,
        ))
    };
    let short_sides = 3 * (saved(most::<FIQ::NeuronIndexCountQuant>()) - 1);
    let power = SavedModelElement::<FIQ, Power> {
        cortical_index: most(),
        layout: layout(),
        universal_properties: NeuronModelUniversalCorticalProperties {
            cortical_level_psp: CorticalAreaNeuronPotential::new(1.0),
            is_psp_uniform: true,
            is_psp_using_neuron_potential: true,
        },
        cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
        cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
        first_internal: Some(most()),
        first_variance: Some(most()),
    };
    assert_eq!(
        bytes_for(|sizes| sizes.exclusive_power_float_32.cortical_areas = 1),
        saved(power) + short_sides
    );
    let legacy = SavedModelElement::<FIQ, Legacy> {
        cortical_index: most(),
        layout: layout(),
        universal_properties: NeuronModelUniversalCorticalProperties {
            cortical_level_psp: CorticalAreaNeuronPotential::new(1.0),
            is_psp_uniform: true,
            is_psp_using_neuron_potential: true,
        },
        cortical_properties: LegacyProperties {
            consecutive_fire_count_max: u32::MAX,
            ..properties_of(&legacy(0.0, true))
        },
        cortical_variance: NMFeagiLegacyDataCorticalVariance {
            firing_threshold_increment_x: CorticalAreaNeuronPotential::new(1.0),
            firing_threshold_increment_y: CorticalAreaNeuronPotential::new(1.0),
            firing_threshold_increment_z: CorticalAreaNeuronPotential::new(1.0),
        },
        first_internal: Some(most()),
        first_variance: Some(most()),
    };
    assert_eq!(
        bytes_for(|sizes| sizes.feagi_legacy_32_bit.cortical_areas = 1),
        saved(legacy) + short_sides
    );
    let rest = NMFeagiLegacyDataNeuronInternal::<Legacy> {
        refractory_countdown: Period::new(1.0),
    };
    assert_eq!(bytes_for(|sizes| sizes.feagi_legacy_32_bit.neurons_with_internal = 1), saved(rest));

    let bundle = S3TableAxonBundleElement::<FIQ> {
        source: most(),
        destination: most(),
        properties: SMV2VMultiplierDataAxonBundleProperties {
            multiplier: V2VMultiplier::new(1.0),
        },
        first_part: most(),
        parts_end: most(),
    };
    assert_eq!(bytes_for(|sizes| sizes.axon_bundles = 1), saved(bundle));
    assert_eq!(
        bytes_for(|sizes| sizes.axon_bundle_parts = 1),
        saved(S3SynapsesShape::<FIQ>::Lists(most()))
    );
    assert_eq!(bytes_for(|sizes| sizes.neurons = 1), size_of::<Potential>() as u32);

    let lists = |lists: S3ListSizes| S3MemorySizes::default().saved_bytes_at_most::<FIQ>(&lists).unwrap();
    // Mark, length and checksum, the bytes of the indexes, 16 sizes, the burst index and if it started over, and 7 bytes before each list
    assert_eq!(lists(S3ListSizes::default()), 16 + 4 + 16 * saved(u32::MAX) + saved(u32::MAX) + 1 + 3 * 7);
    let rows = S3ListSizes {
        rows: 1,
        ..Default::default()
    };
    assert_eq!(lists(rows) - lists(S3ListSizes::default()), size_of::<S3Row<FIQ>>() as u32);
}

#[test]
fn the_largest_numbers_take_what_is_counted_for_them() {
    largest_items::<FeagiIndexQuantizationLow>();
    largest_items::<FeagiIndexQuantizationLegacy>();
}
