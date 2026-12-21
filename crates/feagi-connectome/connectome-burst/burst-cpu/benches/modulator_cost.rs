//! What modulators cost the engine, measured in pairs, as other builds make a machine noisy. The engines are built all at once. Then, in
//! every round, each runs some bursts in turn, so a slow moment of the machine hits all of them. Each engine is reported as the median over
//! the rounds of its time per burst minus that of its baseline in the same round, and by the difference of the fastest rounds, which other
//! programs disturb least
//!
//! cargo bench --offline -p burst-cpu --bench modulator_cost --features rayon,allow-reshape-edits [-- ROUNDS]
//!
//! The circuit is Power into 100 neurons. Engines that are compared hold the same areas, so the difference is the modulators and nothing else

use burst_basis::burst_engine::BurstEngine;
use burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepModulationReplace, ConnectomeReshapeStepResultantEnum,
    ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd, ModulatorPlacement,
};
use burst_basis::multi_engine::BurstEngineIndex;
use burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use connectome_basis::modulation::{ModulatorIndex, ModulatorKind, ModulatorListIndex, ModulatorSettings, ModulatorStrength, ModulatorTiming};
use connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use connectome_basis::neuron_models::neuron_models::exclusive_power::{
    NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance,
    NMExclusivePowerDataNeuronInternal,
};
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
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
use connectome_basis::synapse_models::voxel_to_voxel::{EngineAxonBundleIndex, SynapseV2VModelDefinition};
use core::hint::black_box;
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::{CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use std::time::Instant;

type FIQ = FeagiIndexQuantizationLegacy;
type Engine = CPURayonBurstEngine<FIQ, ()>;
type CorticalIndex = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;

const DEFAULT_ROUNDS: usize = 300;
const BURSTS_PER_ROUND: usize = 20;

fn layout(neurons: usize) -> NeuronLayoutVoxel<FIQ> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([
        neurons, 1, 1, 1,
    ]))
}

fn add_area(engine: &mut Engine, neurogenesis: NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>) -> CorticalIndex {
    let add = ConnectomeReshapeStepCorticalAreaAdd {
        cortical_area_neurogenesis: neurogenesis,
    };
    match pollster::block_on(engine.run_connectome_edit(add.into())).unwrap() {
        ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaAdd(added)) => added.new_cortical_index,
        _ => panic!("wrong resultant"),
    }
}

fn add_legacy(engine: &mut Engine, neurons: usize, threshold: f32) -> CorticalIndex {
    let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
    add_area(
        engine,
        NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(
            NeurogenesisGeneratorUniformDefault {
                universal_properties: NeuronModelUniversalCorticalProperties {
                    cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                    is_psp_uniform: true,
                    is_psp_using_neuron_potential: false,
                },
                neuron_layout: layout(neurons),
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
                },
                cortical_internal: Default::default(),
                cortical_variance: NMFeagiLegacyDataCorticalVariance {
                    firing_threshold_increment_x: zero,
                    firing_threshold_increment_y: zero,
                    firing_threshold_increment_z: zero,
                },
                neuron_internal: NMFeagiLegacyDataNeuronInternal {
                    refractory_countdown: Period::QUANT_ZERO,
                },
            },
        ))),
    )
}

fn connect(
    engine: &mut Engine,
    source: CorticalIndex,
    source_neurons: usize,
    destination: CorticalIndex,
    destination_neurons: usize,
) -> EngineAxonBundleIndex<<FIQ as FeagiIndexQuantization>::AxonBundleIndexCountQuant> {
    let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout(source_neurons), layout(destination_neurons), ())
        .unwrap()
        .into_enum();
    let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper);
    let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
        source_index: source,
        destination_index: destination,
        synaptogenesis: SMV2VMultiplierQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into(),
        delay: SynapticDelay::SHORTEST,
    };
    match pollster::block_on(engine.run_connectome_edit(add.into())).unwrap() {
        ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::VoxelToVoxelMappingEntryAdd(added)) => {
            added.mapping_axon_index
        }
        _ => panic!("wrong resultant"),
    }
}

/// Power into 100 neurons, with a silent area of `driver_neurons` neurons for each of `areas`. The first `modulators` of them each start a
/// gate on the mapping. With 0 there are no modulators at all
fn circuit(modulators: usize, areas: usize, driver_neurons: usize) -> Engine {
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
                neuron_layout: layout(1),
                cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
                cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
                cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
                neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
            },
        ))),
    );
    let target = add_legacy(&mut engine, 100, 1.0);
    let bundle = connect(&mut engine, power, 1, target, 100);
    // They never fire, as their threshold is out of reach
    let drivers: Vec<CorticalIndex> = (0..areas).map(|_| add_legacy(&mut engine, driver_neurons, 1.0e9)).collect();
    if modulators == 0 {
        return engine;
    }
    let gate = ModulatorSettings::new(ModulatorKind::Gate, 100.0, ModulatorStrength::Fixed, ModulatorTiming::EVERY_FIRE).unwrap();
    let placements = drivers[..modulators].iter().map(|driver| ModulatorPlacement {
        settings: gate,
        driver: Some(*driver),
        previous: None,
    });
    let plan = ConnectomeReshapeStepModulationReplace {
        modulators: placements.collect(),
        lists: vec![(0..modulators).map(|index| ModulatorIndex::new(index as _)).collect()],
        areas: vec![],
        mappings: vec![(bundle, ModulatorListIndex::new(1))],
        learned_mappings: vec![],
    };
    assert!(pollster::block_on(engine.run_connectome_edit(plan.into())).is_ok());
    engine
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn main() {
    // `cargo bench` also passes `--bench`, so the first argument that is a number is the number of rounds
    let rounds = std::env::args()
        .skip(1)
        .find_map(|argument| argument.parse::<usize>().ok())
        .unwrap_or(DEFAULT_ROUNDS)
        .max(1);
    println!("{rounds} rounds of {BURSTS_PER_ROUND} bursts per engine");
    println!("{:<52} {:>12} {:>16} {:>16}", "engine", "burst (us)", "median (+us)", "fastest (+us)");
    // The baseline of each is the same without modulators. The first is that twice, which shows how far to trust the numbers
    for (name, modulators, areas, driver_neurons) in [
        ("no modulators", 0, 20, 1),
        ("1 modulator", 1, 20, 1),
        ("20 modulators", 20, 20, 1),
        ("1 modulator, a silent driver of 100,000 neurons", 1, 1, 100_000),
        ("1 modulator, a silent driver of 1,000,000 neurons", 1, 1, 1_000_000),
    ] {
        let mut engines = [circuit(0, areas, driver_neurons), circuit(modulators, areas, driver_neurons)];
        let mut time = |which: usize| {
            let start = Instant::now();
            for _ in 0..BURSTS_PER_ROUND {
                pollster::block_on(engines[which].run_burst(black_box(false)));
            }
            start.elapsed().as_secs_f64() * 1.0e6 / BURSTS_PER_ROUND as f64
        };
        // The first bursts of an engine pay for first touches
        time(0);
        time(1);
        let (mut plain, mut differences): (Vec<f64>, Vec<f64>) = (Vec::new(), Vec::new());
        let mut fastest = [f64::INFINITY; 2];
        for round in 0..rounds {
            // Neither goes first more often
            let first = round % 2;
            let mut times = [0.0; 2];
            times[first] = time(first);
            times[1 - first] = time(1 - first);
            fastest = [fastest[0].min(times[0]), fastest[1].min(times[1])];
            plain.push(times[0]);
            differences.push(times[1] - times[0]);
        }
        let fastest = fastest[1] - fastest[0];
        println!(
            "{name:<52} {:>12.2} {:>+16.3} {fastest:>+16.3}",
            median(&mut plain),
            median(&mut differences)
        );
    }
}
