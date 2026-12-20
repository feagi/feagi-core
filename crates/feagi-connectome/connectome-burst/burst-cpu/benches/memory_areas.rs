//! What memory areas cost the engine. The circuit of `power_to_feagi_legacy_1m` is the baseline. Then the same with 1 and with 10 memory
//! areas of 50,000 slots that no mapping or input reaches, and with one full
//! memory area of 50,000 long-term neurons that sees a new pattern in every burst, so that it has to make room every time
//!
//! cargo bench -p burst-cpu --bench memory_areas --features rayon,allow-reshape-edits

use burst_basis::burst_engine::BurstEngine;
use burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepMemoryInputAdd, ConnectomeReshapeStepResultantEnum,
    ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use burst_basis::multi_engine::BurstEngineIndex;
use burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use connectome_basis::neuron_layout::linear::NeuronLayoutLinear;
use connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use connectome_basis::neuron_models::model_basis::neurogenesis::from_storage::NeurogenesisByStorage;
use connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use connectome_basis::neuron_models::neuron_models::exclusive_power::{
    NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance, NMExclusivePowerDataNeuronInternal,
};
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::lifecycle::{MemoryArea, MemoryCounters, MemoryGate, MemoryNeuron, MemorySettings};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::pattern::{BurstFingerprint, FiringFingerprint, PatternWindow, PatternWindowPosition, SourceKey};
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::pattern_index::PatternIndex;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::quant_standard_32_bit::NMMemoryFireHashingQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::quantizations::NMMemoryFireHashingQuantEnum;
use connectome_basis::neuron_models::neuron_models::memory_fire_hashing::{
    NMMemoryFireHashingDataCorticalInternal, NMMemoryFireHashingDataCorticalProperties, NMMemoryFireHashingDataCorticalVariance,
    NMMemoryFireHashingDataNeuronInternal,
};
use connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use connectome_basis::neuron_models::neuron_models::NMEnum;
use connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationLegacy};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use core::hint::black_box;
use criterion::{criterion_group, criterion_main, Criterion, Throughput};
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::{CorticalAreaNeuronCount, CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use std::time::Duration;

type FIQ = FeagiIndexQuantizationLegacy;
type Engine = CPURayonBurstEngine<FIQ, ()>;
type CorticalIndex = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;
type Neurogenesis = NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>;
type MemoryModel = NMMemoryFireHashingQuantStandard32Bit;

const NUMBER_OF_BURSTS: usize = 100;
const POWER_DIMENSIONS: [usize; 4] = [1, 1, 1, 1];
const LEGACY_DIMENSIONS: [usize; 4] = [100, 100, 100, 1];
const MEMORY_SLOTS: usize = 50_000;
/// Source areas that make the patterns of the busy memory area. Each fires one neuron per burst, walking through its neurons with the
/// period of its size. The periods are prime, so the whole pattern repeats only after about 1e10 bursts
const SOURCE_PERIODS: [usize; 5] = [97, 101, 103, 107, 109];

fn layout(dimensions: [usize; 4]) -> NeuronLayoutVoxel<FIQ> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked(dimensions))
}

fn add_area(engine: &mut Engine, neurogenesis: Neurogenesis) -> CorticalIndex {
    let add = ConnectomeReshapeStepCorticalAreaAdd { cortical_area_neurogenesis: neurogenesis, draw_key: 0 };
    match pollster::block_on(engine.run_connectome_edit(add.into())).unwrap() {
        ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaAdd(added)) => added.new_cortical_index,
        _ => panic!("wrong resultant"),
    }
}

fn map_all_to_all(engine: &mut Engine, from: CorticalIndex, to: CorticalIndex, from_dimensions: [usize; 4], to_dimensions: [usize; 4]) {
    let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout(from_dimensions), layout(to_dimensions), ()).unwrap().into_enum();
    let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper);
    let add_mapping = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
        source_index: from,
        destination_index: to,
        synaptogenesis: SMV2VMultiplierQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into(),
    };
    assert!(pollster::block_on(engine.run_connectome_edit(add_mapping.into())).is_ok());
}

fn legacy_properties(refractory_period: f32) -> NMFeagiLegacyDataCorticalProperties<NMFeagiLegacyQuantStandard32Bit> {
    let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
    NMFeagiLegacyDataCorticalProperties {
        refractory_period: Period::new(refractory_period),
        firing_threshold: CorticalAreaNeuronPotential::QUANT_ONE,
        leak_coefficient: zero,
        leak_variability: zero,
        postsynaptic_current: zero,
        postsynaptic_current_max: zero,
        degeneration: zero,
        firing_threshold_limit: zero,
        excitability: CorticalAreaNeuronPotential::QUANT_ONE,
        consecutive_fire_count_max: 0,
        snooze_period: Period::QUANT_ZERO,
        is_accumulating_charge: true,
    }
}

fn legacy_variance() -> NMFeagiLegacyDataCorticalVariance<NMFeagiLegacyQuantStandard32Bit> {
    let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
    NMFeagiLegacyDataCorticalVariance { firing_threshold_increment_x: zero, firing_threshold_increment_y: zero, firing_threshold_increment_z: zero }
}

/// The circuit of `power_to_feagi_legacy_1m`: the baseline
fn power_to_feagi_legacy() -> (Engine, CorticalIndex) {
    let mut engine = pollster::block_on(<Engine as BurstEngine<FIQ, ()>>::init_burst_engine(CPURayonBurstEngineInitParameters::default(), BurstEngineIndex(0), ())).unwrap();

    let power = add_area(&mut engine, NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(
        NeurogenesisStorageOrGenerator::Generator(NeurogenesisGeneratorUniformDefault {
            universal_properties: NeuronModelUniversalCorticalProperties {
                cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                is_psp_uniform: true,
                is_psp_using_neuron_potential: false,
            },
            neuron_layout: layout(POWER_DIMENSIONS),
            cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
            cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
            cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
            neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
        }),
    )));
    let legacy = add_area(&mut engine, NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(
        NeurogenesisStorageOrGenerator::Generator(NeurogenesisGeneratorUniformDefault {
            universal_properties: NeuronModelUniversalCorticalProperties {
                cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                is_psp_uniform: false,
                is_psp_using_neuron_potential: false,
            },
            neuron_layout: layout(LEGACY_DIMENSIONS),
            cortical_properties: legacy_properties(1.0),
            cortical_internal: Default::default(),
            cortical_variance: legacy_variance(),
            neuron_internal: NMFeagiLegacyDataNeuronInternal { refractory_countdown: Period::QUANT_ONE },
        }),
    )));
    map_all_to_all(&mut engine, power, legacy, POWER_DIMENSIONS, LEGACY_DIMENSIONS);
    (engine, power)
}

fn memory_properties() -> NMMemoryFireHashingDataCorticalProperties<MemoryModel> {
    NMMemoryFireHashingDataCorticalProperties::new(
        core::num::NonZeroU16::new(1).unwrap(),
        core::num::NonZeroU32::new(100).unwrap(),
        1,
        core::num::NonZeroU32::new(1).unwrap(),
        None,
        true,
        CorticalAreaNeuronPotential::QUANT_ONE,
        CorticalAreaNeuronPotential::QUANT_ONE,
        CorticalAreaNeuronPotential::QUANT_ZERO,
        0,
        0,
        0,
    )
}

fn memory_universal() -> NeuronModelUniversalCorticalProperties<MemoryModel> {
    NeuronModelUniversalCorticalProperties {
        cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
        is_psp_uniform: true,
        is_psp_using_neuron_potential: false,
    }
}

fn memory_layout() -> NeuronLayoutLinear<FIQ> {
    NeuronLayoutLinear::<FIQ>::new(CorticalAreaNeuronCount::quant_from_usize_unchecked(MEMORY_SLOTS))
}

/// A memory area with every slot free and nothing mapped to it
fn add_empty_memory_area(engine: &mut Engine) -> CorticalIndex {
    let generator = NeurogenesisGeneratorUniformDefault::<FIQ, MemoryModel> {
        universal_properties: memory_universal(),
        neuron_layout: memory_layout(),
        cortical_properties: memory_properties(),
        cortical_internal: NMMemoryFireHashingDataCorticalInternal::default(),
        cortical_variance: NMMemoryFireHashingDataCorticalVariance::new(),
        neuron_internal: NMMemoryFireHashingDataNeuronInternal::default(),
    };
    add_area(engine, NMEnum::MemoryFireHashing(NMMemoryFireHashingQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(generator))))
}

/// The neurons of a full area: every slot holds a long-term neuron of a pattern no source will make. Made by the lifecycle itself
fn long_term_neurons() -> Vec<NMMemoryFireHashingDataNeuronInternal<MemoryModel>> {
    let mut neurons = vec![MemoryNeuron::default(); MEMORY_SLOTS];
    let mut table = vec![PatternIndex::EMPTY; PatternIndex::table_length(MEMORY_SLOTS)];
    let mut short_term = vec![0u32; MEMORY_SLOTS];
    let mut counters = MemoryCounters::default();
    let mut ring = [0u64];
    let mut position = PatternWindowPosition::default();
    // Any short-term neuron with a lifespan of 1 or more becomes long-term at the start of the next step
    let settings = MemorySettings {
        initial_lifespan: core::num::NonZeroU32::new(100).unwrap(),
        lifespan_growth: 1,
        longterm_threshold: core::num::NonZeroU32::new(1).unwrap(),
        most_neurons: None,
        makes_room: false,
    };
    let mut area = MemoryArea::new(&mut neurons[..], PatternIndex::new(&mut table).unwrap(), &mut short_term, &mut counters).unwrap();
    for token in 0..MEMORY_SLOTS as u32 {
        let mut fires = FiringFingerprint::default();
        fires.add(token);
        let mut burst = BurstFingerprint::default();
        burst.add_source(SourceKey::new(u64::MAX), fires);
        let pattern = PatternWindow::new(&mut ring, &mut position).push(burst);
        area.step(pattern, &settings, MemoryGate::default(), |_| {});
    }
    area.step(None, &settings, MemoryGate::default(), |_| {});
    assert_eq!(counters.long_term() as usize, MEMORY_SLOTS);
    neurons
        .into_iter()
        .map(|memory| NMMemoryFireHashingDataNeuronInternal::new(memory, CorticalAreaNeuronPotential::QUANT_ZERO, 0, 0))
        .collect()
}

/// A memory area full of long-term neurons, that has every source area as input
fn add_full_memory_area(engine: &mut Engine, power: CorticalIndex) -> CorticalIndex {
    let storage = NeurogenesisByStorage::<FIQ, MemoryModel>::new(
        memory_layout(),
        memory_universal(),
        memory_properties(),
        NMMemoryFireHashingDataCorticalInternal::default(),
        NMMemoryFireHashingDataCorticalVariance::new(),
        long_term_neurons(),
    );
    let memory = add_area(engine, NMEnum::MemoryFireHashing(NMMemoryFireHashingQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Storage(storage))));
    for (key, period) in SOURCE_PERIODS.iter().enumerate() {
        // Neuron `n` fires in burst `n + 1` and then every `period` bursts, as its refractory period is `period - 1`. Power reaches it in burst 1
        let countdowns = (0..*period).map(|neuron| NMFeagiLegacyDataNeuronInternal { refractory_countdown: Period::new((neuron + 1) as f32) }).collect();
        let storage = NeurogenesisByStorage::<FIQ, NMFeagiLegacyQuantStandard32Bit>::new(
            layout([*period, 1, 1, 1]),
            NeuronModelUniversalCorticalProperties {
                cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                is_psp_uniform: true,
                is_psp_using_neuron_potential: false,
            },
            legacy_properties((*period - 1) as f32),
            Default::default(),
            legacy_variance(),
            countdowns,
        );
        let source = add_area(engine, NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Storage(storage))));
        map_all_to_all(engine, power, source, POWER_DIMENSIONS, [*period, 1, 1, 1]);
        let add_input = ConnectomeReshapeStepMemoryInputAdd { source_index: source, memory_index: memory, source_key: key as u64 + 1 };
        assert!(pollster::block_on(engine.run_connectome_edit(add_input.into())).is_ok());
    }
    memory
}

fn bench_memory_areas(c: &mut Criterion) {
    let mut group = c.benchmark_group("memory_areas");
    // Throughput in elements/s is the average burst frequency in Hz
    group.throughput(Throughput::Elements(NUMBER_OF_BURSTS as u64));
    group.sample_size(20);
    group.warm_up_time(Duration::from_secs(3));
    group.measurement_time(Duration::from_secs(20));

    let mut run = |name: &str, mut engine: Engine| {
        group.bench_function(name, |b| {
            b.iter(|| {
                for _ in 0..NUMBER_OF_BURSTS {
                    pollster::block_on(engine.run_burst(black_box(false)));
                }
            });
        });
    };

    // The baseline twice, to show the noise
    run("baseline_1", power_to_feagi_legacy().0);
    run("baseline_2", power_to_feagi_legacy().0);
    for unused in [1usize, 10] {
        let (mut engine, _) = power_to_feagi_legacy();
        for _ in 0..unused {
            add_empty_memory_area(&mut engine);
        }
        run(&format!("plus_{unused}_unused_memory_areas"), engine);
    }
    let (mut engine, power) = power_to_feagi_legacy();
    add_full_memory_area(&mut engine, power);
    run("plus_1_full_memory_area_making_room_every_burst", engine);
    // The baseline once more, to show drift over the run
    run("baseline_3", power_to_feagi_legacy().0);
    group.finish();
}

criterion_group!(benches, bench_memory_areas);
criterion_main!(benches);
