//! Brains with the same kind of synapses, but split up very differently over their mappings. No way of
//! sharing out the work between threads may be good for one of them and bad for another

use burst_basis::burst_engine::BurstEngine;
use burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepResultantEnum, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use burst_basis::multi_engine::BurstEngineIndex;
use burst_cpu::parallel_burst_engines::rayon_engine::{BurstThreads, CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::neuron_models::model_basis::NeuronModel;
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
use connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::all_to_all::ConnectivityRuleMapperAllToAll;
use connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use core::hint::black_box;
use criterion::{criterion_group, criterion_main, Criterion, Throughput};
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::{CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use std::num::NonZeroUsize;

type Fiq = FeagiIndexQuantizationLegacy;
type Engine = CPURayonBurstEngine<Fiq, ()>;
type Area = (EngineCorticalIndex<u32>, usize);

const NUMBER_OF_BURSTS: usize = 100;
/// Entered by 1 million synapses of a single mapping
const HUGE_AREA: usize = 1_000_000;
const TINY_AREAS: usize = 500;
const NEURONS_OF_TINY_AREA: usize = 8;
/// Each tiny area sends to this many of the next ones, with 64 synapses each
const TINY_MAPPINGS_PER_AREA: usize = 8;
const NEURONS_OF_RING_AREA: usize = 64;

// cargo bench -p burst-cpu --bench synapse_shapes --features rayon,allow-reshape-edits

fn layout(neurons: usize) -> NeuronLayoutVoxel<Fiq> {
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([
        neurons, 1, 1, 1,
    ]))
}

fn universal<NM: NeuronModel<MembranePotentialQuant = f32>>() -> NeuronModelUniversalCorticalProperties<NM> {
    NeuronModelUniversalCorticalProperties {
        cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
        is_psp_uniform: true,
        is_psp_using_neuron_potential: false,
    }
}

fn add_area(engine: &mut Engine, neurogenesis: NMEnum<NMNeurogenesisStorageOrGeneratorTag<Fiq>>, neurons: usize) -> Area {
    let add = ConnectomeReshapeStepCorticalAreaAdd {
        cortical_area_neurogenesis: neurogenesis,
    };
    match pollster::block_on(engine.run_connectome_edit(add.into())).unwrap() {
        ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaAdd(added)) => {
            (added.new_cortical_index, neurons)
        }
        _ => panic!("wrong resultant"),
    }
}

/// Fires every burst
fn add_power(engine: &mut Engine) -> Area {
    let generator = NeurogenesisGeneratorUniformDefault {
        universal_properties: universal(),
        neuron_layout: layout(1),
        cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
        cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
        cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
        neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
    };
    add_area(
        engine,
        NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(NeurogenesisStorageOrGenerator::Generator(generator))),
        1,
    )
}

/// Fires every other burst once it gets input from Power
fn add_legacy(engine: &mut Engine, neurons: usize) -> Area {
    let zero = CorticalAreaNeuronPotential::QUANT_ZERO;
    let generator = NeurogenesisGeneratorUniformDefault {
        universal_properties: universal(),
        neuron_layout: layout(neurons),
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
            is_accumulating_charge: false,
        },
        cortical_internal: Default::default(),
        cortical_variance: NMFeagiLegacyDataCorticalVariance {
            firing_threshold_increment_x: zero,
            firing_threshold_increment_y: zero,
            firing_threshold_increment_z: zero,
        },
        neuron_internal: NMFeagiLegacyDataNeuronInternal {
            refractory_countdown: Period::QUANT_ONE,
        },
    };
    add_area(
        engine,
        NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(NeurogenesisStorageOrGenerator::Generator(
            generator,
        ))),
        neurons,
    )
}

fn connect_all(engine: &mut Engine, source: Area, destination: Area) {
    let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout(source.1), layout(destination.1), ())
        .unwrap()
        .into_enum();
    let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper).into_storage_or_generator_enum();
    let add = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
        source_index: source.0,
        destination_index: destination.0,
        synaptogenesis: SMV2VMultiplierQuantEnum::Float32(synaptogenesis).into(),
        delay: SynapticDelay::SHORTEST,
    };
    assert!(pollster::block_on(engine.run_connectome_edit(add.into())).is_ok());
}

fn new_engine(has_huge: bool, has_tiny: bool) -> Engine {
    let parameters = CPURayonBurstEngineInitParameters::default();
    let mut engine = pollster::block_on(<Engine as BurstEngine<Fiq, ()>>::init_burst_engine(parameters, BurstEngineIndex(0), ())).unwrap();
    let power = add_power(&mut engine);
    if has_huge {
        let huge = add_legacy(&mut engine, HUGE_AREA);
        connect_all(&mut engine, power, huge);
    }
    if has_tiny {
        let areas: Vec<Area> = (0..TINY_AREAS).map(|_| add_legacy(&mut engine, NEURONS_OF_TINY_AREA)).collect();
        for (number, area) in areas.iter().enumerate() {
            connect_all(&mut engine, power, *area);
            for next in 1..=TINY_MAPPINGS_PER_AREA {
                connect_all(&mut engine, *area, areas[(number + next) % TINY_AREAS]);
            }
        }
    }
    engine
}

fn bench_synapse_shapes(c: &mut Criterion) {
    // Throughput in elements/s is the average burst frequency in Hz
    let mut group = c.benchmark_group("synapse_shapes");
    group.throughput(Throughput::Elements(NUMBER_OF_BURSTS as u64));
    for (name, has_huge, has_tiny) in [("one_huge", true, false), ("4500_tiny", false, true), ("mixed", true, true)] {
        let mut engine = None;
        group.bench_function(name, |b| {
            let engine = engine.get_or_insert_with(|| new_engine(has_huge, has_tiny));
            b.iter(|| {
                for _ in 0..NUMBER_OF_BURSTS {
                    pollster::block_on(engine.run_burst(black_box(false)));
                }
            });
        });
    }
    group.finish();
}

/// Areas in a ring, each sending from all neurons to all of the next
fn new_ring(areas: usize, threads: BurstThreads) -> Engine {
    let parameters = CPURayonBurstEngineInitParameters {
        threads,
        ..Default::default()
    };
    let mut engine = pollster::block_on(<Engine as BurstEngine<Fiq, ()>>::init_burst_engine(parameters, BurstEngineIndex(0), ())).unwrap();
    let power = add_power(&mut engine);
    let ring: Vec<Area> = (0..areas).map(|_| add_legacy(&mut engine, NEURONS_OF_RING_AREA)).collect();
    for (number, area) in ring.iter().enumerate() {
        connect_all(&mut engine, power, *area);
        connect_all(&mut engine, *area, ring[(number + 1) % areas]);
    }
    engine
}

/// The automatic number of threads should be about as fast as the fastest of the others, for every size
fn bench_thread_counts(c: &mut Criterion) {
    for areas in [1, 5, 20, 75, 300, 1200] {
        let mut group = c.benchmark_group(format!("threads_for_{}_synapses", areas * NEURONS_OF_RING_AREA * NEURONS_OF_RING_AREA));
        group.throughput(Throughput::Elements(1));
        let exactly = |threads| BurstThreads::Exactly(NonZeroUsize::new(threads).unwrap());
        for threads in [BurstThreads::Automatic, exactly(1), exactly(2), exactly(4), exactly(8)] {
            let mut engine = None;
            group.bench_function(format!("{threads:?}"), |b| {
                let engine = engine.get_or_insert_with(|| new_ring(areas, threads));
                b.iter(|| pollster::block_on(engine.run_burst(black_box(false))));
            });
        }
        group.finish();
    }
}

criterion_group!(benches, bench_synapse_shapes, bench_thread_counts);
criterion_main!(benches);
