use criterion::{criterion_group, criterion_main, Criterion, Throughput};
use core::hint::black_box;
use burst_basis::burst_engine::BurstEngine;
use burst_basis::connectome_reshaping::{ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepEnum};
use burst_basis::multi_engine::BurstEngineIndex;
use burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitParameters};
use connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use connectome_basis::neuron_models::neuron_models::NMEnum;
use connectome_basis::neuron_models::neuron_models::exclusive_power::{NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance, NMExclusivePowerDataNeuronInternal};
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use connectome_basis::neuron_models::neuron_models::neurogenesis_generator_uniform_defaults::NeurogenesisGeneratorUniformDefault;
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::{CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};

const NUMBER_OF_SETS: usize = 100;

// cargo bench -p burst-cpu --bench rayon_10_million --features rayon,allow-reshape-edits

fn bench_10_million(c: &mut Criterion) {

    let rayon_init = CPURayonBurstEngineInitParameters;
    let mut rayon_engine = pollster::block_on(
        <CPURayonBurstEngine<FeagiIndexQuantizationLegacy, ()> as BurstEngine<FeagiIndexQuantizationLegacy, ()>>::init_burst_engine(
        rayon_init, BurstEngineIndex(0), ()))
        .unwrap();

    let add_10_million_neuron_area: ConnectomeReshapeStepCorticalAreaAdd<FeagiIndexQuantizationLegacy>
        = ConnectomeReshapeStepCorticalAreaAdd {
        cortical_area_neurogenesis: NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(
            NeurogenesisStorageOrGenerator::Generator(NeurogenesisGeneratorUniformDefault {
                universal_properties: NeuronModelUniversalCorticalProperties {
                    cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                    is_psp_uniform: true,
                    is_psp_using_neuron_potential: false,
                },
                // X, Y, Z, density
                //cortical_context: DimensionalCorticalAreaDimensions::new_dimensions_from_usize([1000, 100, 100, 1]).unwrap(),
                neuron_layout: NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([1000, 100, 100, 1])),
                cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
                cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
                cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
                neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
            }),
        )),
    };


    pollster::block_on(rayon_engine.run_connectome_edit(add_10_million_neuron_area.into())).unwrap();

    // Throughput in elements/s is the average burst frequency in Hz
    let mut group = c.benchmark_group("Benchmark Rayon with 10M Neurons");
    group.throughput(Throughput::Elements(NUMBER_OF_SETS as u64));
    group.bench_function("bursts", |b| {
        b.iter(|| {
            for _ in 0..NUMBER_OF_SETS {
                pollster::block_on(rayon_engine.run_burst(black_box(false)));
            }
        });
    });
    group.finish();


}


criterion_group!(benches, bench_10_million);
criterion_main!(benches);