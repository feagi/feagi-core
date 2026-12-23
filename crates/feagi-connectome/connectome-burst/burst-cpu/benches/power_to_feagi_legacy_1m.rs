use criterion::{criterion_group, criterion_main, Criterion, Throughput};
use core::hint::black_box;
use burst_basis::burst_engine::BurstEngine;
use burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepResultantEnum, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use burst_basis::multi_engine::BurstEngineIndex;
use burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::neuron_models::neuron_models::exclusive_power::{NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance, NMExclusivePowerDataNeuronInternal};
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::{NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal};
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use connectome_basis::neuron_models::neuron_models::NMEnum;
use connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationLegacy};
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use connectome_basis::synapse_models::plasticity::{OneSidedFiring, PlasticityRuleSettings, PlasticityWindow};
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_plastic::{
    plastic_generator_parameters, PlasticityMode, SMV2VPlasticDataAxonBundleProperties, SMV2VPlasticQuantEnum,
};
use connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::generator::VoxelToVoxelSynaptogenesisGenerator;
use connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::{CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};

type FIQ = FeagiIndexQuantizationLegacy;
type Engine = CPURayonBurstEngine<FIQ, ()>;
type CorticalIndex = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;

const NUMBER_OF_BURSTS: usize = 100;

/// A single neuron, as power areas have
const POWER_DIMENSIONS: [usize; 4] = [1, 1, 1, 1];
/// A cube of 1 million neurons, so 1 million synapses from power
const LEGACY_DIMENSIONS: [usize; 4] = [100, 100, 100, 1];
/// Two areas of this size mapped all to all have 1 million synapses too, but 1000 enter each neuron
const MANY_INPUTS_DIMENSIONS: [usize; 4] = [10, 10, 10, 1];

// cargo bench -p burst-cpu --bench power_to_feagi_legacy_1m --features rayon,allow-reshape-edits

fn layout(dimensions: [usize; 4]) -> NeuronLayoutVoxel<FIQ> {
    // X, Y, Z, density
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked(dimensions))
}

fn add_area(engine: &mut Engine, neurogenesis: NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>) -> CorticalIndex {
    let add = ConnectomeReshapeStepCorticalAreaAdd { cortical_area_neurogenesis: neurogenesis };
    match pollster::block_on(engine.run_connectome_edit(add.into())).unwrap() {
        ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaAdd(added)) => added.new_cortical_index,
        _ => panic!("wrong resultant"),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Synapses {
    Fixed,
    /// Every synapse learns in every burst, without changing what fires
    Learning,
}

fn add_all_to_all(engine: &mut Engine, (source_index, source): (CorticalIndex, [usize; 4]), (destination_index, destination): (CorticalIndex, [usize; 4]), synapses: Synapses) {
    let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout(source), layout(destination), ()).unwrap().into_enum();
    let synaptogenesis = match synapses {
        Synapses::Fixed => {
            let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper);
            SMV2VMultiplierQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into()
        }
        Synapses::Learning => {
            let properties = SMV2VPlasticDataAxonBundleProperties {
                start_weight: 1.0,
                is_inhibitory: false,
                mode: PlasticityMode::CoFiring,
                rule: PlasticityRuleSettings {
                    window: PlasticityWindow::new(1).unwrap(),
                    constant: 1,
                    ltp_multiplier: 1,
                    ltd_multiplier: 0,
                    learning_rate: 0.5,
                    trace_decay_bursts: 25,
                    max_weight: Some(1.0),
                    one_sided_firing: OneSidedFiring::Weakens,
                    is_associative: false,
                },
            };
            let synaptogenesis = VoxelToVoxelSynaptogenesisGenerator::new(mapper, plastic_generator_parameters(properties).unwrap());
            SMV2VPlasticQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into()
        }
    };
    let add_mapping = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd { source_index, destination_index, synaptogenesis, delay: SynapticDelay::SHORTEST };
    assert!(pollster::block_on(engine.run_connectome_edit(add_mapping.into())).is_ok());
}

/// A power area mapped all to all onto a Feagi Legacy area. Power fires every burst, with enough potential
/// for every Legacy neuron to fire. Having a refractory period of 1 burst, they then do every other one.
/// Gives the Legacy area too
fn power_to_feagi_legacy(legacy_dimensions: [usize; 4], synapses: Synapses) -> (Engine, CorticalIndex) {
    let mut engine = pollster::block_on(<Engine as BurstEngine<FIQ, ()>>::init_burst_engine(CPURayonBurstEngineInitParameters::default(), BurstEngineIndex(0), ())).unwrap();

    let power = add_area(&mut engine, NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(
        NeurogenesisStorageOrGenerator::Generator(NeurogenesisGeneratorUniformDefault {
            universal_properties: NeuronModelUniversalCorticalProperties {
                cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                // Otherwise it would be split over all 1 million synapses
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

    let legacy = add_legacy_area(&mut engine, legacy_dimensions);
    add_all_to_all(&mut engine, (power, POWER_DIMENSIONS), (legacy, legacy_dimensions), synapses);
    (engine, legacy)
}

/// With the properties cortical areas of this model are created with by default
fn add_legacy_area(engine: &mut Engine, dimensions: [usize; 4]) -> CorticalIndex {
    let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
    add_area(engine, NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(
        NeurogenesisStorageOrGenerator::Generator(NeurogenesisGeneratorUniformDefault {
            universal_properties: NeuronModelUniversalCorticalProperties {
                cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                is_psp_uniform: false,
                is_psp_using_neuron_potential: false,
            },
            neuron_layout: layout(dimensions),
            cortical_properties: NMFeagiLegacyDataCorticalProperties {
                refractory_period: Period::QUANT_ONE,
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
            },
            cortical_internal: Default::default(),
            cortical_variance: NMFeagiLegacyDataCorticalVariance {
                firing_threshold_increment_x: zero,
                firing_threshold_increment_y: zero,
                firing_threshold_increment_z: zero,
            },
            neuron_internal: NMFeagiLegacyDataNeuronInternal { refractory_countdown: Period::QUANT_ONE },
        }),
    )))
}

/// The same, with a second Legacy area of the same size after it, so that 1000 synapses enter each of its
/// neurons
fn many_inputs(synapses: Synapses) -> Engine {
    let (mut engine, first) = power_to_feagi_legacy(MANY_INPUTS_DIMENSIONS, Synapses::Fixed);
    let second = add_legacy_area(&mut engine, MANY_INPUTS_DIMENSIONS);
    add_all_to_all(&mut engine, (first, MANY_INPUTS_DIMENSIONS), (second, MANY_INPUTS_DIMENSIONS), synapses);
    engine
}

fn bench_power_to_feagi_legacy_1m(c: &mut Criterion) {
    // Throughput in elements/s is the average burst frequency in Hz
    let mut group = c.benchmark_group("power_to_feagi_legacy_1m");
    group.throughput(Throughput::Elements(NUMBER_OF_BURSTS as u64));
    let engines: [(&str, fn() -> Engine); 4] = [
        ("bursts", || power_to_feagi_legacy(LEGACY_DIMENSIONS, Synapses::Fixed).0),
        ("bursts_learning", || power_to_feagi_legacy(LEGACY_DIMENSIONS, Synapses::Learning).0),
        ("bursts_many_inputs", || many_inputs(Synapses::Fixed)),
        ("bursts_many_inputs_learning", || many_inputs(Synapses::Learning)),
    ];
    for (name, make_engine) in engines {
        let mut engine = make_engine();
        group.bench_function(name, |b| {
            b.iter(|| {
                for _ in 0..NUMBER_OF_BURSTS {
                    pollster::block_on(engine.run_burst(black_box(false)));
                }
            });
        });
    }
    group.finish();
}

criterion_group!(benches, bench_power_to_feagi_legacy_1m);
criterion_main!(benches);
