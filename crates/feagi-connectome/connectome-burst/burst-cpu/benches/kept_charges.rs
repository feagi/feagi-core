use burst_basis::burst_engine::BurstEngine;
use burst_basis::connectome_editing::ConnectomeEditResultantEnum;
use burst_basis::connectome_reshaping::{ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepResultantEnum};
use burst_basis::multi_engine::BurstEngineIndex;
use burst_basis::neuron_io::{BurstEngineNeuronIo, NeuronSignal};
use burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::{
    NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal,
};
use connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use connectome_basis::neuron_models::neuron_models::NMEnum;
use connectome_basis::quantization_levels::{FeagiIndexQuantization, FeagiIndexQuantizationLegacy};
use core::hint::black_box;
use criterion::{criterion_group, criterion_main, Criterion};
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use feagi_basis::prelude::QuantizedUnsignedIntegerTrait;

type FIQ = FeagiIndexQuantizationLegacy;
type Engine = CPURayonBurstEngine<FIQ, ()>;
type CorticalIndex = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;

// What it costs to keep the charge neurons fire with: `cargo bench -p burst-cpu --bench kept_charges --features rayon,allow-reshape-edits`
// The same area with and without its charges kept, so that the difference is their cost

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
                    constant_leak: CorticalAreaNeuronPotential::QUANT_ZERO,
                    homeostat: None,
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

/// An area of `neurons` neurons that fire in every burst they get input in
fn engine_with(neurons: usize) -> (Engine, CorticalIndex) {
    let mut engine = pollster::block_on(<Engine as BurstEngine<FIQ, ()>>::init_burst_engine(
        CPURayonBurstEngineInitParameters::default(),
        BurstEngineIndex(0),
        (),
    ))
    .unwrap();
    let area = add_legacy(&mut engine, neurons, 1.0);
    (engine, area)
}

/// Chooses the areas, runs the burst and reads the fires, as the burst loop does
fn bench_cost(c: &mut Criterion) {
    let mut group = c.benchmark_group("kept_charges");
    for (size, neurons) in [("1", 1), ("32x32x1", 1024), ("128x128x3", 49_152), ("2m", 2_000_000)] {
        for number_fired in [0, neurons.min(49_152)] {
            let (mut engine, area) = engine_with(neurons);
            let input: Vec<NeuronSignal<FIQ>> = (0..number_fired)
                .map(|neuron| NeuronSignal {
                    neuron: CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron),
                    potential: 1.5,
                })
                .collect();
            for (name, kept) in [("without", &[][..]), ("with", &[area][..])] {
                group.bench_function(format!("{size}_{number_fired}_fired_{name}"), |b| {
                    b.iter(|| {
                        engine.add_neuron_input(area, &input).unwrap();
                        engine.keep_charges(kept);
                        pollster::block_on(engine.run_burst(black_box(false)));
                        let mut sum = 0.0;
                        if kept.is_empty() {
                            engine.for_each_fired_neuron(area, |_| sum += 1.0).unwrap();
                        } else {
                            engine.for_each_fired_neuron_with_charge(area, |_, charge| sum += charge).unwrap();
                        }
                        sum
                    })
                });
            }
        }
    }
    group.finish();
}

criterion_group!(benches, bench_cost);
criterion_main!(benches);
