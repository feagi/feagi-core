//! A brain is filled with the index sizes of a genome and narrowed to those of the chip. That has to give what filling it with the
//! small ones gives, byte by byte, and to say everything that there is too much of

use super::connectome::S3Connectome;
use super::engine::S3BurstEngine;
use super::memory_plan::{S3Layouts, S3PlanError, PIECE_ALIGNMENT};
use super::on_computer::{S3ConnectomeFiller, S3FillingError};
use super::saved_brains_tests::in_flash;
use super::saving::S3SavedBrain;
use super::test_brains::{add_area, add_mapping};
use crate::burst_basis::multi_engine::BurstEngineIndex;
use crate::burst_basis::neuron_io::BurstEngineNeuronIo;
use crate::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::exclusive_power::{
    NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance,
    NMExclusivePowerDataNeuronInternal,
};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use crate::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationLegacy, FeagiIndexQuantizationLow};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::projector::ConnectivityRuleMapperProjector;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::vector::{
    ConnectivityRuleMapperVector, ConnectivityRuleVectorElement, ConnectivityRuleVectorParameters,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::{ConnectivityRuleMapper, ConnectivityRuleMapperEnum};
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::VoxelToVoxelSynaptogenesisGenerator;
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use crate::basis::collections::spatial::writer::{SpatialIndexerWriterDecrementing, SpatialIndexerWriterIncrementing};
use crate::basis::neurons::{CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use crate::basis::prelude::{QuantizedDecimalTrait, QuantizedUnsignedIntegerTrait};

type Wide = FeagiIndexQuantizationLegacy;
type Narrow = FeagiIndexQuantizationLow;
type Area<FIQ> = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;
type Neurogenesis<FIQ> = NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>;
type Rule<FIQ> = ConnectivityRuleMapperEnum<FIQ>;

/// What the small indexes count to
const MOST: usize = u16::MAX as usize;

//region Parts of brains

fn layout<FIQ: FeagiIndexQuantization>(size: [usize; 4]) -> NeuronLayoutVoxel<FIQ> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked(size))
}

fn power<FIQ: FeagiIndexQuantization>(size: [usize; 4]) -> Neurogenesis<FIQ> {
    let generator = NeurogenesisGeneratorUniformDefault {
        universal_properties: NeuronModelUniversalCorticalProperties {
            cortical_level_psp: CorticalAreaNeuronPotential::new(1.0),
            is_psp_uniform: true,
            is_psp_using_neuron_potential: false,
        },
        neuron_layout: layout(size),
        cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
        cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
        cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
        neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
    };
    NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(NeurogenesisStorageOrGenerator::Generator(generator)))
}

/// Shares its potential. With `all`, it also rests and has a threshold per neuron and a limit of fires in a row
fn legacy<FIQ: FeagiIndexQuantization>(size: [usize; 4], all: bool) -> Neurogenesis<FIQ> {
    let potential = CorticalAreaNeuronPotential::new;
    let if_all = |value: f32| if all { value } else { 0.0 };
    let generator = NeurogenesisGeneratorUniformDefault {
        universal_properties: NeuronModelUniversalCorticalProperties {
            cortical_level_psp: potential(2.0),
            is_psp_uniform: false,
            is_psp_using_neuron_potential: false,
        },
        neuron_layout: layout(size),
        cortical_properties: NMFeagiLegacyDataCorticalProperties {
            refractory_period: Period::new(if_all(1.0)),
            firing_threshold: potential(1.0),
            leak_coefficient: potential(0.1),
            leak_variability: potential(0.0),
            constant_leak: potential(0.0),
            homeostat: None,
            postsynaptic_current: potential(0.0),
            postsynaptic_current_max: potential(0.0),
            degeneration: potential(0.0),
            firing_threshold_limit: potential(0.0),
            excitability: potential(0.7),
            consecutive_fire_count_max: if all { 2 } else { 0 },
            snooze_period: Period::new(if_all(3.0)),
            is_accumulating_charge: true,
        },
        cortical_internal: Default::default(),
        cortical_variance: NMFeagiLegacyDataCorticalVariance {
            firing_threshold_increment_x: potential(if_all(0.25)),
            firing_threshold_increment_y: potential(if_all(0.5)),
            firing_threshold_increment_z: potential(if_all(0.125)),
        },
        neuron_internal: NMFeagiLegacyDataNeuronInternal {
            refractory_countdown: Period::new(0.0),
        },
    };
    NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(
        generator,
    )))
}

fn connect<FIQ: FeagiIndexQuantization>(filler: &mut S3ConnectomeFiller<FIQ>, source: Area<FIQ>, destination: Area<FIQ>, rule: Rule<FIQ>) {
    let generator: VoxelToVoxelSynaptogenesisGenerator<FIQ, _> = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(rule);
    let mapping = SMV2VMultiplierQuantEnum::Float32(generator.into_storage_or_generator_enum()).into();
    add_mapping(filler, source, destination, mapping, SynapticDelay::SHORTEST).unwrap();
}

fn projector<FIQ: FeagiIndexQuantization>(size: [usize; 4]) -> Rule<FIQ> {
    ConnectivityRuleMapperProjector::init_generator(layout(size), layout(size), ())
        .unwrap()
        .into_enum()
}

/// Something of everything: both models, all shapes of synapses, areas that don't end at a whole group
fn brain<FIQ: FeagiIndexQuantization>() -> S3Connectome<FIQ> {
    const SIZE: [usize; 4] = [5, 3, 7, 1];
    let mut filler = S3ConnectomeFiller::<FIQ>::default();
    let power = add_area(&mut filler, 0, &power(SIZE)).unwrap();
    let first = add_area(&mut filler, 1, &legacy(SIZE, true)).unwrap();
    let second = add_area(&mut filler, 2, &legacy(SIZE, true)).unwrap();
    let to_the_right = |by: usize| ConnectivityRuleVectorElement {
        x: (true, QuantizedUnsignedIntegerTrait::quant_from_usize_unchecked(by)),
        y: (false, QuantizedUnsignedIntegerTrait::quant_from_usize_unchecked(0)),
        z: (false, QuantizedUnsignedIntegerTrait::quant_from_usize_unchecked(0)),
    };
    let another_and_itself = ConnectivityRuleVectorParameters(vec![to_the_right(2), to_the_right(0)]);
    connect(&mut filler, power, first, projector(SIZE));
    let all_to_all = ConnectivityRuleMapperAllToAll::init_generator(layout(SIZE), layout(SIZE), ()).unwrap();
    connect(&mut filler, first, second, all_to_all.into_enum());
    let lists = ConnectivityRuleMapperVector::init_generator(layout(SIZE), layout(SIZE), another_and_itself).unwrap();
    connect(&mut filler, second, first, lists.into_enum());
    filler.finish().unwrap()
}

fn save<FIQ: FeagiIndexQuantization>(brain: &S3Connectome<FIQ>) -> Vec<u8> {
    let mut bytes = vec![0; 1 << 16];
    let used = brain.save(&mut bytes).unwrap();
    bytes.truncate(used);
    bytes
}

/// Which neurons fire in 100 bursts, as burst, area and neuron
fn fired(brain: S3Connectome<Narrow>) -> Vec<(usize, usize, usize)> {
    let areas = brain.neurons.table_cortical.len();
    let mut engine = S3BurstEngine::new(brain, 7, BurstEngineIndex(0)).unwrap();
    let mut fired = vec![];
    for burst in 0..100 {
        engine.run_a_burst();
        for area in 0..areas {
            let index = EngineCorticalIndex::quant_from_usize_unchecked(area);
            engine
                .for_each_fired_neuron(index, |neuron| fired.push((burst, area, neuron.quant_to_usize())))
                .unwrap();
        }
    }
    fired
}

fn areas_only(areas: impl IntoIterator<Item = Neurogenesis<Wide>>) -> S3Connectome<Wide> {
    let mut filler = S3ConnectomeFiller::<Wide>::default();
    for (index, area) in areas.into_iter().enumerate() {
        add_area(&mut filler, index, &area).unwrap();
    }
    filler.finish().unwrap()
}

/// Of each kind there is too much of, how many are needed
fn reasons(brain: S3Connectome<Wide>) -> Vec<(&'static str, usize)> {
    let refused = brain.narrowed::<Narrow>().err().unwrap_or_default().into_iter();
    refused
        .map(|reason| match reason {
            S3FillingError::ExceedsIndexQuantization { what, needed, most } => {
                assert_eq!(most, MOST, "{what}");
                (what, needed)
            }
            other => panic!("{other:?}"),
        })
        .collect()
}

const PLACES: &str = "places for neurons, as each area starts at a whole group";
const SHARES: &str = "neurons that share their potential";

//endregion

/// A layout that counts from the other end keeps doing so
#[test]
fn the_order_of_the_neurons_stays() {
    fn brain<FIQ: FeagiIndexQuantization>() -> S3Connectome<FIQ> {
        let mut area = power([5, 3, 7, 2]);
        let NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(NeurogenesisStorageOrGenerator::Generator(generator))) = &mut area else {
            unreachable!()
        };
        let size = DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([5, 3, 7, 2]);
        generator.neuron_layout = NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterDecrementing>(size);
        let mut filler = S3ConnectomeFiller::default();
        add_area(&mut filler, 0, &area).unwrap();
        filler.finish().unwrap()
    }
    let narrowed = save(&brain::<Wide>().narrowed::<Narrow>().unwrap());
    assert_eq!(narrowed, save(&brain::<Narrow>()));
    assert_ne!(narrowed, save(&areas_only([power([5, 3, 7, 2])]).narrowed::<Narrow>().unwrap()));
}

#[test]
fn a_narrowed_brain_is_the_one_filled_with_small_indexes() {
    let expected = brain::<Narrow>();
    let bundles = &expected.axon_bundles;
    assert!(
        !bundles.rows.is_empty() && !bundles.list_destinations.is_empty(),
        "a kind of synapse list isn't tested"
    );
    let model = &expected.models.feagi_legacy_32_bit;
    assert!(!model.variance.is_empty() && !model.internal.is_empty() && !expected.neurons.shares.is_empty());

    let narrowed = brain::<Wide>().narrowed::<Narrow>().unwrap();
    assert_eq!(narrowed.check(), Ok(()));
    assert_eq!(save(&narrowed), save(&expected));
    // Not in the saved brain, as loading works them out again
    let variance = |brain: &S3Connectome<Narrow>| -> Vec<u32> {
        let variance = brain.models.feagi_legacy_32_bit.variance.iter();
        variance
            .map(|variance| variance.firing_threshold_offset.quant_to_f32().to_bits())
            .collect()
    };
    assert_eq!(variance(&narrowed), variance(&expected));
    // Nor are the values that the engine works out for an area, so both have to fire in the same way
    let fired = fired(narrowed);
    assert_eq!(fired, self::fired(expected));
    assert!(fired.iter().any(|(_, area, _)| *area > 0), "only the power area fired");
}

#[test]
fn the_largest_that_fits_passes_and_one_more_does_not() {
    assert_eq!(reasons(areas_only([power([MOST, 1, 1, 1])])), []);
    assert_eq!(
        reasons(areas_only([power([MOST + 1, 1, 1, 1])])),
        [("neurons", MOST + 1), (PLACES, MOST + 1)]
    );
}

/// 3 neurons fewer than there could be, but the second area starts at a whole group
#[test]
fn places_can_run_out_before_neurons() {
    let sizes = |first, second| areas_only([power([first, 1, 1, 1]), power([second, 1, 1, 1])]);
    assert_eq!(reasons(sizes(1, MOST - 4)), []);
    assert_eq!(reasons(sizes(1, MOST - 3)), [(PLACES, MOST + 1)]);
}

#[test]
fn everything_there_is_too_much_of_is_told_at_once() {
    let areas = MOST + 1;
    let brain = areas_only((0..areas).map(|_| legacy([1, 1, 1, 1], false)));
    let places = 4 * MOST + 1;
    let expected = [
        ("cortical areas", areas),
        ("neurons", areas),
        (PLACES, places),
        ("blocks of neurons", areas),
        (SHARES, areas),
    ];
    assert_eq!(reasons(brain), expected);
}

#[test]
fn too_many_mappings_are_refused() {
    let with_mappings = |mappings: usize| {
        let mut filler = S3ConnectomeFiller::<Wide>::default();
        let source = add_area(&mut filler, 0, &power([1, 1, 1, 1])).unwrap();
        let destination = add_area(&mut filler, 1, &legacy([1, 1, 1, 1], false)).unwrap();
        for _ in 0..mappings {
            connect(&mut filler, source, destination, projector([1, 1, 1, 1]));
        }
        filler.finish().unwrap()
    };
    assert_eq!(reasons(with_mappings(MOST)), []);
    assert_eq!(reasons(with_mappings(MOST + 1)), [("mappings", MOST + 1)]);
}

/// With larger indexes its tables are larger too, so the ones of the chip would promise that it fits
#[test]
fn loading_plans_with_the_layouts_of_its_own_index_sizes() {
    let mut bytes = vec![0; 1 << 16];
    let used = brain::<Wide>().save(&mut bytes).unwrap();
    let saved = S3SavedBrain::<Wide>::open(in_flash(&bytes[..used], 0)).unwrap();
    let bytes_with = |layouts| -> u32 {
        let needs = saved.memory_sizes().needs::<Wide>(layouts);
        needs.iter().map(|need| need.count * need.layout.bytes).sum()
    };
    let needed = bytes_with(S3Layouts::Here);
    assert!(needed > bytes_with(S3Layouts::Chip) + PIECE_ALIGNMENT);
    let available = needed.next_multiple_of(PIECE_ALIGNMENT) - PIECE_ALIGNMENT;
    assert!(matches!(saved.plan(&[available]), Err(S3PlanError::TooLarge { needed: said, .. }) if said == needed));
    assert!(saved.plan(&[available + PIECE_ALIGNMENT]).is_ok());
}
