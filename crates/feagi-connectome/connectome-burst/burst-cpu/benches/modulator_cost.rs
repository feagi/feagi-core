use burst_basis::burst_engine::BurstEngine;
use burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepModulationReplace, ConnectomeReshapeStepResultantEnum,
    ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd, ModulatorPlacement,
};
use burst_basis::multi_engine::BurstEngineIndex;
use burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use connectome_basis::modulation::{
    MappingModulationIndex, ModulatorIndex, ModulatorKind, ModulatorSettings, ModulatorStrength, ModulatorTiming, Subscription,
};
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
use criterion::{criterion_group, criterion_main, Criterion};
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::{CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};

type FIQ = FeagiIndexQuantizationLegacy;
type Engine = CPURayonBurstEngine<FIQ, ()>;
type CorticalIndex = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;

// What the level step costs, for information: `cargo bench -p burst-cpu --bench modulator_cost --features rayon,allow-reshape-edits`
// The same small circuit with and without the plan, so that the difference is the cost of the modulators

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

/// Power into 100 neurons, with gates on that mapping, each driven by an area of `driver_neurons` neurons that stays silent.
/// With `modulators` of 0 there is no plan
fn circuit(modulators: usize, driver_neurons: usize) -> Engine {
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
    if modulators == 0 {
        return engine;
    }
    let gate = ModulatorSettings::new(ModulatorKind::Gate, 100.0, ModulatorStrength::Fixed, ModulatorTiming::FollowsDriver, None).unwrap();
    let mut placements = Vec::new();
    for _ in 0..modulators {
        // Never fires: its threshold is out of reach
        let driver = add_legacy(&mut engine, driver_neurons, 1.0e9);
        placements.push(ModulatorPlacement {
            settings: gate,
            driver,
            previous: None,
        });
    }
    let subscriptions = (0..modulators)
        .map(|index| Subscription {
            list: 1,
            modulator: ModulatorIndex::new(index as _),
        })
        .collect();
    let plan = ConnectomeReshapeStepModulationReplace {
        modulators: placements,
        subscriptions,
        neuron_areas: vec![],
        memory_areas: vec![],
        mappings: vec![(bundle, MappingModulationIndex::new(1))],
    };
    assert!(pollster::block_on(engine.run_connectome_edit(plan.into())).is_ok());
    engine
}

fn bench_cost(c: &mut Criterion) {
    let mut group = c.benchmark_group("modulator_cost");
    for (name, modulators, driver_neurons) in [
        ("no_plan_100_neurons", 0, 1),
        ("one_modulator_driver_of_100000_silent_neurons", 1, 100_000),
        ("twenty_modulators", 20, 1),
    ] {
        // The area count differs between the cases, but the drivers are silent and a neuron costs next to nothing
        let mut engine = circuit(modulators, driver_neurons);
        group.bench_function(name, |b| b.iter(|| pollster::block_on(engine.run_burst(black_box(false)))));
    }
    group.finish();
}

criterion_group!(benches, bench_cost);
criterion_main!(benches);
