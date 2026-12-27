//! One small brain at every index quantization level, and areas too large for the 16 bit ones
#![cfg(all(feature = "burst-cpu", feature = "allow-reshape-edits"))]

use crate::burst_basis::burst_engine::BurstEngine;
use crate::burst_basis::connectome_editing::{ConnectomeEditEnum, ConnectomeEditResultantEnum};
use crate::burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepLearnedMappingAdd, ConnectomeReshapeStepMemoryInputAdd, ConnectomeReshapeStepResultantEnum,
    ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use crate::burst_basis::memory_inspection::{
    ConnectomeEditQueryMemories, ConnectomeEditQueryMemoryLinks, MemoryAnswer, MemoryLinkEnd, MemoryLinkRange, MemoryLinksQuantEnum,
};
use crate::burst_basis::multi_engine::BurstEngineIndex;
use crate::burst_basis::neuron_io::{BurstEngineNeuronIo, NeuronSignal};
use crate::burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use crate::connectome_basis::neuron_layout::linear::NeuronLayoutLinear;
use crate::connectome_basis::neuron_layout::voxel::{NeuronLayoutRestrictionVoxelError, NeuronLayoutVoxel};
use crate::connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use crate::connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use crate::connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use crate::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantEnum;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::wrapped as memory_wrapped;
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::{
    NMFeagiLegacyMemoryDataCorticalInternal, NMFeagiLegacyMemoryDataCorticalProperties,
    NMFeagiLegacyMemoryDataCorticalVariance, NMFeagiLegacyMemoryDataNeuronInternal,
};
use crate::connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use crate::connectome_basis::neuron_models::neuron_models::NMEnum;
use crate::connectome_basis::quantization_levels::*;
use crate::connectome_basis::synapse_models::plasticity::{OneSidedFiring, PlasticityRuleSettings, PlasticityWindow};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::pattern::{
    ConnectivityRuleMapperPattern, ConnectivityRulePatternPair, ConnectivityRulePatternParameters, PatternElementValue,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use crate::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::float_32::SMV2VPlasticFloat32Definition;
use crate::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    plastic_generator_parameters, PlasticityMode, SMV2VPlasticDataAxonBundleProperties, SMV2VPlasticQuantEnum,
};
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::VoxelToVoxelSynaptogenesisGenerator;
use crate::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use crate::connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use core::num::{NonZeroU16};
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::{CorticalAreaNeuronCount, CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use crate::basis::parallelism::block_on_thread;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;

const BURSTS: usize = 50;
const NEURONS: usize = 6;
const MEMORY_SLOTS: usize = 8;

type Engine<FIQ> = CPURayonBurstEngine<FIQ, ()>;
type Area<FIQ> = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;
type Neurogenesis<FIQ> = NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>;

fn new_engine<FIQ: FeagiIndexQuantization>() -> Engine<FIQ> {
    block_on_thread(<Engine<FIQ> as BurstEngine<FIQ, ()>>::init_burst_engine(CPURayonBurstEngineInitParameters::default(), BurstEngineIndex(0), ()))
        .unwrap()
}

fn edit<FIQ: FeagiIndexQuantization>(engine: &mut Engine<FIQ>, edit: ConnectomeEditEnum<FIQ>) -> Result<ConnectomeEditResultantEnum<FIQ>, String> {
    block_on_thread(engine.run_connectome_edit(edit)).map_err(|error| format!("{error:?}"))
}

fn add_area<FIQ: FeagiIndexQuantization>(engine: &mut Engine<FIQ>, neurogenesis: Neurogenesis<FIQ>) -> Result<Area<FIQ>, String> {
    match edit(engine, ConnectomeReshapeStepCorticalAreaAdd { cortical_area_neurogenesis: neurogenesis }.into())? {
        ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaAdd(added)) => Ok(added.new_cortical_index),
        _ => panic!("wrong resultant"),
    }
}

fn layout<FIQ: FeagiIndexQuantization>(dimensions: [usize; 4]) -> NeuronLayoutVoxel<FIQ> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked(dimensions))
}

fn legacy<FIQ: FeagiIndexQuantization>(dimensions: [usize; 4], threshold: f32) -> Neurogenesis<FIQ> {
    let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
    let generator = NeurogenesisGeneratorUniformDefault::<FIQ, NMFeagiLegacyQuantStandard32Bit> {
        universal_properties: NeuronModelUniversalCorticalProperties {
            cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
            is_psp_uniform: true,
            is_psp_using_neuron_potential: false,
        },
        neuron_layout: layout(dimensions),
        cortical_properties: NMFeagiLegacyDataCorticalProperties {
            refractory_period: Period::QUANT_ZERO,
            firing_threshold: CorticalAreaNeuronPotential::new(threshold),
            leak_coefficient: zero,
            leak_variability: zero,
            postsynaptic_current: zero,
            postsynaptic_current_max: zero,
            degeneration: zero,
            firing_threshold_limit: zero,
            excitability: CorticalAreaNeuronPotential::QUANT_ONE,
            consecutive_fire_count_max: 0,
            snooze_period: Period::QUANT_ZERO,
            is_accumulating_charge: false,
            constant_leak: zero,
            homeostat: None,
        },
        cortical_internal: Default::default(),
        cortical_variance: NMFeagiLegacyDataCorticalVariance {
            firing_threshold_increment_x: zero,
            firing_threshold_increment_y: zero,
            firing_threshold_increment_z: zero,
        },
        neuron_internal: NMFeagiLegacyDataNeuronInternal::new(Period::QUANT_ZERO),
    };
    NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(generator)))
}

fn memory<FIQ: FeagiIndexQuantization>() -> Neurogenesis<FIQ> {
    let one = CorticalAreaNeuronPotential::QUANT_ONE;
    let generator = NeurogenesisGeneratorUniformDefault::<FIQ, NMFeagiLegacyMemoryQuantStandard32Bit> {
        universal_properties: NeuronModelUniversalCorticalProperties {
            cortical_level_psp: one,
            is_psp_uniform: true,
            is_psp_using_neuron_potential: false,
        },
        neuron_layout: NeuronLayoutLinear::new(CorticalAreaNeuronCount::quant_from_usize_unchecked(MEMORY_SLOTS)),
        cortical_properties: NMFeagiLegacyMemoryDataCorticalProperties::new(
            NonZeroU16::new(2).unwrap(),
            memory_wrapped::Period::new(1_000.0),
            memory_wrapped::Period::new(1.0),
            memory_wrapped::Period::new(2_000.0),
            None,
            true,
            one,
            one,
            CorticalAreaNeuronPotential::QUANT_ZERO,
            memory_wrapped::Period::QUANT_ZERO,
            0,
            memory_wrapped::Period::QUANT_ZERO,
        ),
        cortical_internal: NMFeagiLegacyMemoryDataCorticalInternal::default(),
        cortical_variance: NMFeagiLegacyMemoryDataCorticalVariance::new(),
        neuron_internal: NMFeagiLegacyMemoryDataNeuronInternal::default(),
    };
    NMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(generator)))
}

/// The birth numbers of the memories formed or recalled in the last burst. Neuron IO does not offer the firing of memory areas
fn fired_memories<FIQ: FeagiIndexQuantization>(engine: &mut Engine<FIQ>, area: Area<FIQ>) -> Vec<u64> {
    let slots = FIQ::NeuronIndexCountQuant::quant_from_usize_unchecked(0)..FIQ::NeuronIndexCountQuant::quant_from_usize_unchecked(32);
    match edit(engine, ConnectomeEditQueryMemories { area, slots }.into()).unwrap() {
        ConnectomeEditResultantEnum::QueryMemories(answer) => answer
            .0
            .expect("a memory area")
            .memories
            .iter()
            .filter(|memory| memory.since_last_recall == Some(0) || memory.since_formed == 0)
            .map(|memory| u64::from(memory.birth_number))
            .collect(),
        _ => panic!("wrong resultant"),
    }
}

/// The fired neurons of input, relay and target, and the memories that fired, in each burst. `learns` off leaves the plastic weights as they start
fn small_brain<FIQ: FeagiIndexQuantization>(learns: bool) -> Vec<[Vec<u64>; 4]> {
    let mut engine = new_engine::<FIQ>();
    let line = [NEURONS, 1, 1, 1];
    let input = add_area(&mut engine, legacy::<FIQ>(line, 1.0)).unwrap();
    let relay = add_area(&mut engine, legacy::<FIQ>(line, 1.0)).unwrap();
    let target = add_area(&mut engine, legacy::<FIQ>(line, 11.0)).unwrap();
    let remembers = add_area(&mut engine, memory::<FIQ>()).unwrap();

    use PatternElementValue::{SameAsSource, SourceOffset, Wildcard};
    let pattern = ConnectivityRulePatternParameters(vec![
        ConnectivityRulePatternPair { source: [Wildcard; 3], destination: [SameAsSource; 3] },
        ConnectivityRulePatternPair { source: [Wildcard; 3], destination: [SourceOffset(1), SameAsSource, SameAsSource] },
    ]);
    let mapper = ConnectivityRuleMapperPattern::init_generator(layout::<FIQ>(line), layout::<FIQ>(line), pattern).unwrap().into_enum();
    let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper).into_storage_or_generator_enum();
    let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
        source_index: input,
        destination_index: relay,
        synaptogenesis: SMV2VMultiplierQuantEnum::Float32(synaptogenesis).into(),
        delay: SynapticDelay::SHORTEST,
    };
    edit(&mut engine, add.into()).unwrap();

    let properties = SMV2VPlasticDataAxonBundleProperties {
        start_weight: 4.0,
        is_inhibitory: false,
        mode: if learns { PlasticityMode::CoFiring } else { PlasticityMode::Off },
        rule: PlasticityRuleSettings {
            window: PlasticityWindow::new(2).unwrap(),
            constant: 1,
            ltp_multiplier: 0,
            ltd_multiplier: 1,
            learning_rate: 1.0,
            trace_decay_bursts: 10,
            max_weight: Some(20.0),
            one_sided_firing: OneSidedFiring::Weakens,
            is_associative: false,
        },
    };
    let all = ConnectivityRuleMapperAllToAll::init_generator(layout::<FIQ>(line), layout::<FIQ>(line), ()).unwrap().into_enum();
    let parameters = plastic_generator_parameters::<SMV2VPlasticFloat32Definition>(properties.clone()).unwrap();
    let generator = VoxelToVoxelSynaptogenesisGenerator::<FIQ, SMV2VPlasticFloat32Definition>::new(all, parameters);
    let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
        source_index: relay,
        destination_index: target,
        synaptogenesis: SMV2VPlasticQuantEnum::Float32(generator.into_storage_or_generator_enum()).into(),
        delay: SynapticDelay::SHORTEST,
    };
    edit(&mut engine, add.into()).unwrap();

    edit(&mut engine, ConnectomeReshapeStepMemoryInputAdd { source_index: input, memory_index: remembers, source_key: 7 }.into()).unwrap();
    let rule = PlasticityRuleSettings { is_associative: true, ltp_multiplier: 1, ..properties.rule.clone() };
    let learned = ConnectomeReshapeStepLearnedMappingAdd {
        source_index: remembers,
        destination_index: target,
        properties: SMV2VPlasticQuantEnum::Float32(SMV2VPlasticDataAxonBundleProperties {
            mode: PlasticityMode::CoFiring,
            rule,
            ..properties
        }),
        delay: SynapticDelay::SHORTEST,
        most_links: None,
        links_refused: 0,
        was_ever_full: false,
    };
    edit(&mut engine, learned.into()).unwrap();

    let mut bursts: Vec<[Vec<u64>; 4]> = (0..BURSTS)
        .map(|burst| {
            let first = (burst % 3) * 2;
            let signals = [first, first + 1].map(|neuron| NeuronSignal::<FIQ> {
                neuron: CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron),
                potential: 5.0,
            });
            engine.add_neuron_input(input, &signals).unwrap();
            block_on_thread(engine.run_burst(false));
            let [a, b, c] = [input, relay, target].map(|area| {
                let mut fired = Vec::new();
                engine.for_each_fired_neuron(area, |neuron| fired.push(neuron.quant_to_u64_unchecked())).unwrap();
                fired.sort_unstable();
                fired
            });
            [a, b, c, fired_memories(&mut engine, remembers)]
        })
        .collect();
    // One more entry: what the memories learned, as neuron and weight
    let links = (0..3).flat_map(|birth_number| {
        let query = ConnectomeEditQueryMemoryLinks {
            area: remembers,
            birth_number,
            other: target,
            links: MemoryLinkRange::Outgoing(0..32),
        };
        let ConnectomeEditResultantEnum::QueryMemoryLinks(answer) = edit(&mut engine, query.into()).unwrap() else {
            panic!("wrong resultant")
        };
        let MemoryAnswer::Found(Some(MemoryLinksQuantEnum::Float32(page))) = answer.0 else {
            panic!("a memory")
        };
        let page = page.links;
        page.iter()
            .flat_map(|link| match link.other_end {
                MemoryLinkEnd::Neuron(neuron) => [neuron.quant_to_u64_unchecked(), u64::from(link.weight.to_bits())],
                MemoryLinkEnd::Memory(_) => panic!("the other end is not a memory area"),
            })
            .collect::<Vec<_>>()
    });
    bursts.push([links.collect(), Vec::new(), Vec::new(), Vec::new()]);
    bursts
}

#[test]
fn every_level_fires_as_standard_does() {
    let standard = small_brain::<FeagiIndexQuantizationStandard>(true);
    let fires: [usize; 4] = core::array::from_fn(|area| standard.iter().map(|burst| burst[area].len()).sum());
    assert!(fires.iter().all(|total| *total > 0), "an area never fires, so this compares nothing: {fires:?}");
    assert!(!standard[standard.len() - 1][0].is_empty(), "no link was learned, so learned links are not compared");
    assert!(standard != small_brain::<FeagiIndexQuantizationStandard>(false), "learning changes no fire, so plasticity is not compared");
    assert_eq!(small_brain::<FeagiIndexQuantizationLegacy>(true), standard, "Legacy");
    assert_eq!(small_brain::<FeagiIndexQuantizationMini>(true), standard, "Mini");
    assert_eq!(small_brain::<FeagiIndexQuantizationLow>(true), standard, "Low");
    assert_eq!(small_brain::<FeagiIndexQuantizationHigh>(true), standard, "High");
    assert_eq!(small_brain::<FeagiIndexQuantizationSupah>(true), standard, "Supah");
}

/// Areas that hold more neurons than 16 bits count: one is refused when it is made, two when the second is added
fn oversized_areas_are_errors<FIQ: FeagiIndexQuantization>() {
    for sizes in [[700u32, 100, 1, 1], [70_000, 1, 1, 1]] {
        let refused = NeuronLayoutVoxel::<FIQ>::checked_dimensions(sizes);
        assert!(matches!(refused, Err(NeuronLayoutRestrictionVoxelError::TooManyNeurons)), "{sizes:?}");
    }
    let mut engine = new_engine::<FIQ>();
    add_area(&mut engine, legacy::<FIQ>([35_000, 1, 1, 1], 1.0)).unwrap();
    add_area(&mut engine, legacy::<FIQ>([35_000, 1, 1, 1], 1.0)).unwrap_err();
}

#[test]
fn an_area_of_70000_neurons_is_an_error_with_16_bit_indexes() {
    oversized_areas_are_errors::<FeagiIndexQuantizationMini>();
    oversized_areas_are_errors::<FeagiIndexQuantizationLow>();
    assert!(NeuronLayoutVoxel::<FeagiIndexQuantizationStandard>::checked_dimensions([70_000u32, 1, 1, 1]).is_ok());
}
