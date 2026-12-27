//! What memory areas cost the engine, measured in pairs, as other builds make a machine noisy. The circuit of `power_to_feagi_legacy_1m` is
//! the baseline. The engines are built all at once. Then, in every round, each engine runs 10 bursts in turn, so a slow moment of the
//! machine hits all of them. Each engine is reported as the median over the rounds of its time divided by the baseline's in the same
//! round, and by its fastest round. The baseline is in twice: if the second does not come out at 0.99 to 1.01, the run does not count
//!
//! cargo bench --offline -p burst-cpu --bench memory_areas --features rayon,allow-reshape-edits [-- ROUNDS]
//!
//! Engines: the baseline, the baseline again, plus 1 and plus 10 memory areas of 50,000 slots that no mapping or input reaches (limit: at
//! most 2% more per unused area), plus one full memory area of 50,000 long-term neurons that makes room in every burst, and plus one memory
//! area of 20 bursts with a twin of each of its sources, that replays in every burst, and plus one full memory area of 20 bursts with five
//! sources of 100,000 neurons and a twin of each, so that the replay passes over 50,000 slots five times and every new window packs large
//! sources. The default is 100 rounds

use burst_basis::burst_engine::BurstEngine;
use burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepMemoryInputAdd, ConnectomeReshapeStepMemoryReplayAdd,
    ConnectomeReshapeStepResultantEnum,
    ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use burst_basis::multi_engine::BurstEngineIndex;
use burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::wrapped as memory_wrapped;
use connectome_basis::neuron_layout::linear::NeuronLayoutLinear;
use connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use connectome_basis::neuron_models::model_basis::neurogenesis::from_storage::NeurogenesisByStorage;
use connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisStartData;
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
use connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::lifecycle::{MemoryCounters, MemoryNeuron, MemorySettings};
use burst_cpu::neuron_model_dynamics::feagi_legacy_memory::lifecycle::{MemoryArea, MemoryGate};
use connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::pattern::SourceKey;
use burst_cpu::neuron_model_dynamics::feagi_legacy_memory::pattern::{BurstFingerprint, FiringFingerprint, PatternWindow, PatternWindowPosition};
use burst_cpu::neuron_model_dynamics::feagi_legacy_memory::pattern_index::PatternIndex;
use connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantEnum;
use connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::{
    NMFeagiLegacyMemoryDataCorticalInternal, NMFeagiLegacyMemoryDataCorticalProperties, NMFeagiLegacyMemoryDataCorticalVariance,
    NMFeagiLegacyMemoryDataNeuronInternal,
};
use connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use connectome_basis::neuron_models::neuron_models::NMEnum;
use connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationLegacy};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use core::hint::black_box;
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::{CorticalAreaNeuronCount, CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;
use std::time::Instant;

type FIQ = FeagiIndexQuantizationLegacy;
type Engine = CPURayonBurstEngine<FIQ, ()>;
type CorticalIndex = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;
type Neurogenesis = NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>;
type MemoryModel = NMFeagiLegacyMemoryQuantStandard32Bit;

const BURSTS_PER_ROUND: usize = 10;
const DEFAULT_ROUNDS: usize = 100;
const POWER_DIMENSIONS: [usize; 4] = [1, 1, 1, 1];
const LEGACY_DIMENSIONS: [usize; 4] = [100, 100, 100, 1];
const MEMORY_SLOTS: usize = 50_000;
/// Source areas that make the patterns of the busy memory area. Each fires one neuron per burst, walking through its neurons with the
/// period of its size. The periods are prime, so the whole pattern repeats only after about 1e10 bursts
const SOURCE_PERIODS: [usize; 5] = [97, 101, 103, 107, 109];
const LARGE_SOURCE_PERIODS: [usize; 5] = [100_003, 100_019, 100_043, 100_049, 100_057];

fn layout(dimensions: [usize; 4]) -> NeuronLayoutVoxel<FIQ> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked(dimensions))
}

fn add_area(engine: &mut Engine, neurogenesis: Neurogenesis) -> CorticalIndex {
    let add = ConnectomeReshapeStepCorticalAreaAdd { cortical_area_neurogenesis: neurogenesis };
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
        delay: SynapticDelay::SHORTEST,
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
        constant_leak: CorticalAreaNeuronPotential::QUANT_ZERO,
        homeostat: None,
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
            neuron_internal: NMFeagiLegacyDataNeuronInternal::new(Period::QUANT_ONE),
        }),
    )));
    map_all_to_all(&mut engine, power, legacy, POWER_DIMENSIONS, LEGACY_DIMENSIONS);
    (engine, power)
}

fn memory_properties(depth: u16) -> NMFeagiLegacyMemoryDataCorticalProperties<MemoryModel> {
    NMFeagiLegacyMemoryDataCorticalProperties::new(
        core::num::NonZeroU16::new(depth).unwrap(),
        memory_wrapped::Period::new(100.0),
        memory_wrapped::Period::new(1.0),
        memory_wrapped::Period::new(1.0),
        None,
        true,
        CorticalAreaNeuronPotential::QUANT_ONE,
        CorticalAreaNeuronPotential::QUANT_ONE,
        CorticalAreaNeuronPotential::QUANT_ZERO,
        memory_wrapped::Period::new(0.0),
        0,
        memory_wrapped::Period::new(0.0),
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
        cortical_properties: memory_properties(1),
        cortical_internal: NMFeagiLegacyMemoryDataCorticalInternal::default(),
        cortical_variance: NMFeagiLegacyMemoryDataCorticalVariance::new(),
        neuron_internal: NMFeagiLegacyMemoryDataNeuronInternal::default(),
    };
    add_area(engine, NMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(generator))))
}

/// The neurons of a full area: every slot holds a long-term neuron of a pattern no source will make. Made by the lifecycle itself
fn long_term_neurons() -> Vec<NMFeagiLegacyMemoryDataNeuronInternal<MemoryModel>> {
    let mut neurons = vec![MemoryNeuron::<MemoryModel>::default(); MEMORY_SLOTS];
    let mut table = vec![PatternIndex::<FIQ>::EMPTY; PatternIndex::<FIQ>::table_length(MEMORY_SLOTS)];
    let mut short_term = vec![0u32; MEMORY_SLOTS];
    let mut counters = MemoryCounters::default();
    let mut ring = [0u64];
    let mut position = PatternWindowPosition::default();
    // Any short-term neuron with a lifespan of 1 or more becomes long-term at the start of the next step
    let settings = MemorySettings {
        initial_lifespan: memory_wrapped::Period::new(100.0),
        lifespan_growth: memory_wrapped::Period::new(1.0),
        longterm_threshold: memory_wrapped::Period::new(1.0),
        most_neurons: None,
        makes_room: false,
    };
    let mut area = MemoryArea::new(
        &mut neurons[..],
        PatternIndex::<FIQ>::new(&mut table).unwrap(),
        &mut short_term,
        &mut counters,
    )
    .unwrap();
    for token in 0..MEMORY_SLOTS as u32 {
        let mut fires = FiringFingerprint::default();
        fires.add(token.into());
        let mut burst = BurstFingerprint::default();
        burst.add_source(SourceKey::new(u64::MAX), fires);
        let pattern = PatternWindow::new(&mut ring, &mut position).push(burst);
        area.step(pattern, &settings, MemoryGate::default(), |_| {});
    }
    area.step(None, &settings, MemoryGate::default(), |_| {});
    assert_eq!(counters.long_term as usize, MEMORY_SLOTS);
    neurons
        .into_iter()
        .map(|memory| {
            NMFeagiLegacyMemoryDataNeuronInternal::new(memory, CorticalAreaNeuronPotential::QUANT_ZERO, memory_wrapped::Period::new(0.0), 0)
        })
        .collect()
}

/// The areas that fire one neuron per burst each, walking through their neurons with their own period, as inputs of `memory`
fn add_sources(engine: &mut Engine, power: CorticalIndex, memory: CorticalIndex, periods: [usize; 5]) -> Vec<(CorticalIndex, usize)> {
    let mut sources = Vec::new();
    for (key, period) in periods.iter().enumerate() {
        // Neuron `n` fires in burst `n + 1` and then every `period` bursts, as its refractory period is `period - 1`. Power reaches it in burst 1
        let countdowns = (0..*period).map(|neuron| NMFeagiLegacyDataNeuronInternal::new(Period::new((neuron + 1) as f32))).collect();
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
            NeurogenesisStartData {
                cortical_internal: Default::default(),
                neuron_internal: NMFeagiLegacyDataNeuronInternal { refractory_countdown: Period::QUANT_ONE },
            },
        );
        let source = add_area(engine, NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Storage(storage))));
        map_all_to_all(engine, power, source, POWER_DIMENSIONS, [*period, 1, 1, 1]);
        let add_input = ConnectomeReshapeStepMemoryInputAdd { source_index: source, memory_index: memory, source_key: key as u64 + 1 };
        assert!(pollster::block_on(engine.run_connectome_edit(add_input.into())).is_ok());
        sources.push((source, *period));
    }
    sources
}

/// A memory area full of long-term neurons, that has every source area as input
fn add_full_memory_area(engine: &mut Engine, power: CorticalIndex, depth: u16, periods: [usize; 5]) -> (CorticalIndex, Vec<(CorticalIndex, usize)>) {
    let storage = NeurogenesisByStorage::<FIQ, MemoryModel>::new(
        memory_layout(),
        memory_universal(),
        memory_properties(depth),
        NMFeagiLegacyMemoryDataCorticalInternal::default(),
        NMFeagiLegacyMemoryDataCorticalVariance::new(),
        long_term_neurons(),
        NeurogenesisStartData {
            cortical_internal: Default::default(),
            neuron_internal: NMFeagiLegacyMemoryDataNeuronInternal::default(),
        },
    );
    let memory = add_area(engine, NMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Storage(storage))));
    let sources = add_sources(engine, power, memory, periods);
    (memory, sources)
}

/// An empty memory area of 20 bursts that has every source area as input and a twin of each. It makes a neuron in every burst (the
/// patterns don't repeat), and each neuron fires and replays its window of 20 bursts, so it always has about as many neurons as it lives
/// bursts. The twins have the layout of their sources
fn add_replaying_memory_area(engine: &mut Engine, power: CorticalIndex) -> CorticalIndex {
    let generator = NeurogenesisGeneratorUniformDefault::<FIQ, MemoryModel> {
        universal_properties: memory_universal(),
        neuron_layout: memory_layout(),
        cortical_properties: memory_properties(20),
        cortical_internal: NMFeagiLegacyMemoryDataCorticalInternal::default(),
        cortical_variance: NMFeagiLegacyMemoryDataCorticalVariance::new(),
        neuron_internal: NMFeagiLegacyMemoryDataNeuronInternal::default(),
    };
    let memory = add_area(engine, NMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(generator))));
    let sources = add_sources(engine, power, memory, SOURCE_PERIODS);
    add_twins(engine, memory, sources);
    memory
}

/// A twin of each source, with its layout
fn add_twins(engine: &mut Engine, memory: CorticalIndex, sources: Vec<(CorticalIndex, usize)>) {
    for (source, period) in sources {
        let twin = add_area(engine, NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(
            NeurogenesisGeneratorUniformDefault {
                universal_properties: NeuronModelUniversalCorticalProperties {
                    cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                    is_psp_uniform: true,
                    is_psp_using_neuron_potential: false,
                },
                neuron_layout: layout([period, 1, 1, 1]),
                cortical_properties: legacy_properties(0.0),
                cortical_internal: Default::default(),
                cortical_variance: legacy_variance(),
                neuron_internal: NMFeagiLegacyDataNeuronInternal::new(Period::QUANT_ZERO),
            },
        ))));
        let add_twin = ConnectomeReshapeStepMemoryReplayAdd { source_index: source, memory_index: memory, twin_index: twin };
        assert!(pollster::block_on(engine.run_connectome_edit(add_twin.into())).is_ok());
    }
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(|a, b| a.total_cmp(b));
    values[values.len() / 2]
}

fn main() {
    // `cargo bench` also passes `--bench`, so the first argument that is a number is the number of rounds
    let rounds = std::env::args().skip(1).find_map(|argument| argument.parse::<usize>().ok()).unwrap_or(DEFAULT_ROUNDS).max(1);
    let mut names: Vec<String> = Vec::new();
    let mut engines: Vec<Engine> = Vec::new();
    let mut add = |name: &str, engine: Engine| {
        names.push(name.to_string());
        engines.push(engine);
    };
    add("baseline", power_to_feagi_legacy().0);
    add("baseline again", power_to_feagi_legacy().0);
    for unused in [1usize, 10] {
        let (mut engine, _) = power_to_feagi_legacy();
        for _ in 0..unused {
            add_empty_memory_area(&mut engine);
        }
        add(&format!("+{unused} unused memory areas"), engine);
    }
    let (mut engine, power) = power_to_feagi_legacy();
    add_full_memory_area(&mut engine, power, 1, SOURCE_PERIODS);
    add("+1 full memory area making room every burst", engine);
    let (mut engine, power) = power_to_feagi_legacy();
    let (memory, sources) = add_full_memory_area(&mut engine, power, 20, LARGE_SOURCE_PERIODS);
    add_twins(&mut engine, memory, sources);
    add("+1 full memory area, depth 20, 5 twins of 100,000 neurons", engine);
    let (mut engine, power) = power_to_feagi_legacy();
    add_replaying_memory_area(&mut engine, power);
    add("+1 memory area with twins, depth 20, replaying every burst", engine);

    // Everything runs once before it counts: the first bursts of an engine pay for first touches
    for engine in engines.iter_mut() {
        for _ in 0..BURSTS_PER_ROUND {
            pollster::block_on(engine.run_burst(black_box(false)));
        }
    }
    let mut times: Vec<Vec<f64>> = vec![Vec::with_capacity(rounds); engines.len()];
    for _ in 0..rounds {
        for (engine, times) in engines.iter_mut().zip(times.iter_mut()) {
            let start = Instant::now();
            for _ in 0..BURSTS_PER_ROUND {
                pollster::block_on(engine.run_burst(black_box(false)));
            }
            times.push(start.elapsed().as_secs_f64());
        }
    }

    println!("{rounds} rounds of {BURSTS_PER_ROUND} bursts per engine, all engines in every round");
    println!("{:<62} {:>14} {:>16}", "engine", "median ratio", "fastest (ms/10)");
    let mut ratios = Vec::new();
    for (index, name) in names.iter().enumerate() {
        let mut ratio: Vec<f64> = times[index].iter().zip(&times[0]).map(|(time, base)| time / base).collect();
        let median_ratio = median(&mut ratio);
        let fastest = times[index].iter().copied().fold(f64::INFINITY, f64::min);
        println!("{name:<62} {median_ratio:>14.4} {:>16.3}", fastest * 1000.0);
        ratios.push(median_ratio);
    }
    let is_valid = (0.99..=1.01).contains(&ratios[1]);
    println!(
        "baseline against itself: {:.4}, so the run {}",
        ratios[1],
        if is_valid { "counts" } else { "DOES NOT COUNT (outside 0.99 to 1.01): try again when the machine is quiet" }
    );
    println!("per unused memory area: +{:.2}% (1 area), +{:.2}% (10 areas), limit 2%", (ratios[2] - 1.0) * 100.0, (ratios[3] - 1.0) * 10.0);
}
