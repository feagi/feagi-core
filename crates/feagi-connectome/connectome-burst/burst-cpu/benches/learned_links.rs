//! What learned connections cost the engine, in pairs, as other builds make a machine noisy. The circuit: power fires 5 source areas (each
//! one neuron per burst, walking with a prime period) that are the inputs of a memory area of 50,000 slots, so it makes a new memory in
//! every burst, and power fires an ordinary area `destination` of 1,000 neurons that fires in every burst. Learned mapping: memory area to
//! `destination`, learning every burst (co-firing, window of 4).
//!
//! How the links are made: no link is written by hand. Before anything counts, the engine runs bursts until the mapping holds its links
//! (every new memory is a source candidate and every neuron of `destination` a destination candidate, so each new memory makes 1,000
//! links). The mapping's limit (`most_links`) is the target, so it is full from then on: it makes no more links, and the ones it has go on
//! sending and learning in every burst. The link count is read back from the engine and the run stops if it is not the target.
//! One engine runs under the default limit (`most_links: None`): it is built on another brain, whose memory area makes only one memory (one
//! source area with a single neuron that fires in every burst), so its mapping holds exactly 1 x 1,000 links and stays there.
//!
//! All engines are built at once. Then, in every round, each engine runs 10 bursts in turn, so a slow moment of the machine hits all of them.
//! Engines: the same brain without the learned mapping (twice, to show the noise), and with a mapping of 1,000, 100,000 and 1,000,000 links
//! (each with its own limit); then the one-memory brain without the mapping, and with 1,000 links under the default limit.
//! Each is reported as the median over the rounds of its time per 10 bursts, its ratio to the no-mapping engine of its own brain in the same
//! round, and the cost per link and burst, worked out from the difference to that engine
//!
//! cargo bench --offline -p burst-cpu --bench learned_links --features rayon,allow-reshape-edits [-- ROUNDS]
//!
//! The default is 100 rounds

use burst_basis::burst_engine::BurstEngine;
use burst_basis::connectome_editing::{ConnectomeEditEnum, ConnectomeEditQueryLearnedMapping, ConnectomeEditResultantEnum};
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepLearnedMappingAdd, ConnectomeReshapeStepMemoryInputAdd,
    ConnectomeReshapeStepResultantEnum, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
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
    NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance,
    NMExclusivePowerDataNeuronInternal,
};
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::quant_standard_32_bit::NMFeagiLegacyMemoryQuantStandard32Bit;
use connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::quantizations::NMFeagiLegacyMemoryQuantEnum;
use connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::wrapped as memory_wrapped;
use connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::{
    NMFeagiLegacyMemoryDataCorticalInternal, NMFeagiLegacyMemoryDataCorticalProperties, NMFeagiLegacyMemoryDataCorticalVariance,
    NMFeagiLegacyMemoryDataNeuronInternal,
};
use connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use connectome_basis::neuron_models::neuron_models::NMEnum;
use connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationLegacy};
use connectome_basis::synapse_models::plasticity::{OneSidedFiring, PlasticityRuleSettings, PlasticityWindow};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{PlasticityMode, SMV2VPlasticDataAxonBundleProperties};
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
/// The ordinary area the learned mapping ends in: 1,000 neurons, so every new memory makes 1,000 links
const DESTINATION_DIMENSIONS: [usize; 4] = [10, 10, 10, 1];
const DESTINATION_NEURONS: usize = 1_000;
const MEMORY_SLOTS: usize = 50_000;
/// Source areas that make the patterns of the memory area. Each fires one neuron per burst, walking through its neurons with the period of
/// its size. The periods are prime, so the whole pattern repeats only after about 1e10 bursts
const SOURCE_PERIODS: [usize; 5] = [97, 101, 103, 107, 109];

/// Which brain an engine is built on
#[derive(Clone, Copy, PartialEq)]
enum BrainKind {
    /// 5 source areas, a new memory in every burst
    Many,
    /// One source area with a single neuron that fires in every burst: the memory area makes one memory only
    One,
}

impl BrainKind {
    fn periods(self) -> &'static [usize] {
        match self {
            BrainKind::Many => &SOURCE_PERIODS,
            BrainKind::One => &[1],
        }
    }
}

/// One engine of the run: its brain, and the mapping it holds (`None`: no mapping)
struct Spec {
    name: &'static str,
    kind: BrainKind,
    /// Links the mapping must hold before counting
    links: Option<u32>,
    /// `most_links` of the mapping
    limit: Option<u32>,
    /// Index of the engine without a mapping on the same brain
    base: usize,
}

const SPECS: [Spec; 7] = [
    Spec {
        name: "no mapping",
        kind: BrainKind::Many,
        links: None,
        limit: None,
        base: 0,
    },
    Spec {
        name: "no mapping again",
        kind: BrainKind::Many,
        links: None,
        limit: None,
        base: 0,
    },
    Spec {
        name: "1,000 links (limit 1,000)",
        kind: BrainKind::Many,
        links: Some(1_000),
        limit: Some(1_000),
        base: 0,
    },
    Spec {
        name: "100,000 links (limit 100,000)",
        kind: BrainKind::Many,
        links: Some(100_000),
        limit: Some(100_000),
        base: 0,
    },
    Spec {
        name: "1,000,000 links (limit 1,000,000)",
        kind: BrainKind::Many,
        links: Some(1_000_000),
        limit: Some(1_000_000),
        base: 0,
    },
    Spec {
        name: "no mapping, one memory",
        kind: BrainKind::One,
        links: None,
        limit: None,
        base: 5,
    },
    Spec {
        name: "1,000 links, default limit",
        kind: BrainKind::One,
        links: Some(1_000),
        limit: None,
        base: 5,
    },
];

fn layout(dimensions: [usize; 4]) -> NeuronLayoutVoxel<FIQ> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked(dimensions))
}

fn add_area(engine: &mut Engine, neurogenesis: Neurogenesis) -> CorticalIndex {
    let add = ConnectomeReshapeStepCorticalAreaAdd {
        cortical_area_neurogenesis: neurogenesis,
    };
    match pollster::block_on(engine.run_connectome_edit(add.into())).unwrap() {
        ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaAdd(added)) => added.new_cortical_index,
        _ => panic!("wrong resultant"),
    }
}

fn map_all_to_all(engine: &mut Engine, from: CorticalIndex, to: CorticalIndex, from_dimensions: [usize; 4], to_dimensions: [usize; 4]) {
    let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout(from_dimensions), layout(to_dimensions), ())
        .unwrap()
        .into_enum();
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
    }
}

fn legacy_variance() -> NMFeagiLegacyDataCorticalVariance<NMFeagiLegacyQuantStandard32Bit> {
    let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
    NMFeagiLegacyDataCorticalVariance {
        firing_threshold_increment_x: zero,
        firing_threshold_increment_y: zero,
        firing_threshold_increment_z: zero,
    }
}

/// The circuit of `power_to_feagi_legacy_1m`: the baseline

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

/// The areas that fire one neuron per burst each, walking through their neurons with their own period, as inputs of `memory`
fn add_sources(engine: &mut Engine, power: CorticalIndex, memory: CorticalIndex, periods: &[usize]) -> Vec<(CorticalIndex, usize)> {
    let mut sources = Vec::new();
    for (key, period) in periods.iter().enumerate() {
        // Neuron `n` fires in burst `n + 1` and then every `period` bursts, as its refractory period is `period - 1`. Power reaches it in burst 1
        let countdowns = (0..*period)
            .map(|neuron| NMFeagiLegacyDataNeuronInternal {
                refractory_countdown: Period::new((neuron + 1) as f32),
            })
            .collect();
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
        let source = add_area(
            engine,
            NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Storage(storage))),
        );
        map_all_to_all(engine, power, source, POWER_DIMENSIONS, [*period, 1, 1, 1]);
        let add_input = ConnectomeReshapeStepMemoryInputAdd {
            source_index: source,
            memory_index: memory,
            source_key: key as u64 + 1,
        };
        assert!(pollster::block_on(engine.run_connectome_edit(add_input.into())).is_ok());
        sources.push((source, *period));
    }
    sources
}

/// Power, the destination area (fires in every burst) and a memory area of 50,000 slots with the 5 source areas as inputs. Returns the
/// engine, the memory area and the destination
fn brain(kind: BrainKind) -> (Engine, CorticalIndex, CorticalIndex) {
    let mut engine = pollster::block_on(<Engine as BurstEngine<FIQ, ()>>::init_burst_engine(
        CPURayonBurstEngineInitParameters::default(),
        BurstEngineIndex(0),
        (),
    ))
    .unwrap();
    let power = add_area(
        &mut engine,
        NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(NeurogenesisStorageOrGenerator::Generator(
            NeurogenesisGeneratorUniformDefault {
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
            },
        ))),
    );
    let destination = add_area(
        &mut engine,
        NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(
            NeurogenesisGeneratorUniformDefault {
                universal_properties: NeuronModelUniversalCorticalProperties {
                    cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                    is_psp_uniform: false,
                    is_psp_using_neuron_potential: false,
                },
                neuron_layout: layout(DESTINATION_DIMENSIONS),
                cortical_properties: legacy_properties(1.0),
                cortical_internal: Default::default(),
                cortical_variance: legacy_variance(),
                neuron_internal: NMFeagiLegacyDataNeuronInternal {
                    refractory_countdown: Period::QUANT_ONE,
                },
            },
        ))),
    );
    map_all_to_all(&mut engine, power, destination, POWER_DIMENSIONS, DESTINATION_DIMENSIONS);
    let memory = add_empty_memory_area(&mut engine);
    add_sources(&mut engine, power, memory, kind.periods());
    (engine, memory, destination)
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
    add_area(
        engine,
        NMEnum::FeagiLegacyMemory(NMFeagiLegacyMemoryQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(
            generator,
        ))),
    )
}

fn settings() -> SMV2VPlasticDataAxonBundleProperties {
    SMV2VPlasticDataAxonBundleProperties {
        start_weight: 0.0,
        is_inhibitory: false,
        mode: PlasticityMode::CoFiring,
        rule: PlasticityRuleSettings {
            window: PlasticityWindow::new(4).unwrap(),
            constant: 2,
            ltp_multiplier: 3,
            ltd_multiplier: 1,
            learning_rate: 1.0,
            trace_decay_bursts: 0,
            max_weight: None,
            one_sided_firing: OneSidedFiring::Weakens,
            is_associative: true,
        },
    }
}

fn links_of(engine: &mut Engine, source: CorticalIndex, destination: CorticalIndex) -> u32 {
    let query: ConnectomeEditEnum<FIQ> = ConnectomeEditQueryLearnedMapping { source, destination }.into();
    match pollster::block_on(engine.run_connectome_edit(query)) {
        Ok(ConnectomeEditResultantEnum::QueryLearnedMapping(answer)) => answer.0.expect("the mapping exists").links,
        _ => panic!("the engine answered with something else"),
    }
}

/// The brain with a learned mapping from the memory area to the destination, that holds `target` links before this returns
fn with_learned_mapping(kind: BrainKind, target: u32, limit: Option<u32>) -> Engine {
    let (mut engine, memory, destination) = brain(kind);
    let add = ConnectomeReshapeStepLearnedMappingAdd {
        source_index: memory,
        destination_index: destination,
        properties: settings(),
        delay: SynapticDelay::SHORTEST,
        most_links: limit.and_then(core::num::NonZeroU32::new),
    };
    assert!(pollster::block_on(engine.run_connectome_edit(add.into())).is_ok());
    // Every burst with a new memory adds DESTINATION_NEURONS links, until the mapping is full
    let mut bursts = 0;
    while links_of(&mut engine, memory, destination) < target {
        pollster::block_on(engine.run_burst(false));
        bursts += 1;
        assert!(bursts < 100_000, "the mapping does not fill");
    }
    // A few more, so it is also full in the sense of being at its limit
    for _ in 0..20 {
        pollster::block_on(engine.run_burst(false));
    }
    let links = links_of(&mut engine, memory, destination);
    assert_eq!(links, target, "the mapping holds {links} links, not {target}");
    println!("mapping of {target} links ready after {bursts} bursts (neurons in the destination: {DESTINATION_NEURONS})");
    engine
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(|a, b| a.total_cmp(b));
    values[values.len() / 2]
}

fn main() {
    // `cargo bench` also passes `--bench`, so the first argument that is a number is the number of rounds
    let rounds = std::env::args()
        .skip(1)
        .find_map(|argument| argument.parse::<usize>().ok())
        .unwrap_or(DEFAULT_ROUNDS)
        .max(1);
    let mut engines: Vec<Engine> = Vec::new();
    for spec in SPECS.iter() {
        engines.push(match spec.links {
            Some(target) => with_learned_mapping(spec.kind, target, spec.limit),
            None => brain(spec.kind).0,
        });
    }
    // Everything runs once before it counts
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
    println!(
        "{:<36} {:>14} {:>14} {:>18}",
        "engine", "ms per burst", "median ratio", "ns per link, burst"
    );
    let mut medians = Vec::new();
    for (index, spec) in SPECS.iter().enumerate() {
        let name = spec.name;
        let base = spec.base;
        let mut all = times[index].clone();
        let per_burst = median(&mut all) / BURSTS_PER_ROUND as f64;
        let mut ratio: Vec<f64> = times[index].iter().zip(&times[base]).map(|(time, base)| time / base).collect();
        let median_ratio = median(&mut ratio);
        let links = spec.links.map_or(0.0, |links| links as f64);
        let per_link = if links > 0.0 {
            // The difference is worked out in every round, then the median is taken
            let mut differences: Vec<f64> = times[index]
                .iter()
                .zip(&times[base])
                .map(|(time, base)| (time - base) / BURSTS_PER_ROUND as f64)
                .collect();
            format!("{:.2}", median(&mut differences) / links * 1e9)
        } else {
            "-".to_string()
        };
        println!("{name:<36} {:>14.4} {median_ratio:>14.4} {per_link:>18}", per_burst * 1000.0);
        medians.push(median_ratio);
    }
    println!("no mapping against itself: {:.4}", medians[1]);
}
