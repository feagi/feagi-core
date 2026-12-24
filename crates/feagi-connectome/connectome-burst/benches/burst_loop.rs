use burst_basis::burst_engine::BurstEngine;
use burst_basis::neuron_io::BurstEngineNeuronIo;
use burst_basis::connectome_editing::{ConnectomeEditError, ConnectomeEditQueryMetrics, ConnectomeEditResultantEnum};
use burst_basis::connectome_reshaping::{
    ConnectomeReshapeStepCorticalAreaAdd, ConnectomeReshapeStepResultantEnum, ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd,
};
use burst_basis::multi_engine::{BurstEngineIndex, SingleEngineIndexing};
use burst_cpu::parallel_burst_engines::rayon_engine::{CPURayonBurstEngine, CPURayonBurstEngineInitError, CPURayonBurstEngineInitParameters};
use connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use connectome_basis::neuron_models::model_basis::model_data::NeuronModelUniversalCorticalProperties;
use connectome_basis::neuron_models::model_basis::neurogenesis::NeurogenesisStorageOrGenerator;
use connectome_basis::neuron_models::model_basis::payload_tag::NMNeurogenesisStorageOrGeneratorTag;
use connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use connectome_basis::neuron_models::neuron_models::exclusive_power::quantizations::NMExclusivePowerQuantEnum;
use connectome_basis::neuron_models::neuron_models::exclusive_power::{
    NMExclusivePowerDataCorticalInternal, NMExclusivePowerDataCorticalProperties, NMExclusivePowerDataCorticalVariance, NMExclusivePowerDataNeuronInternal,
};
use connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::NMFeagiLegacyQuantEnum;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use connectome_basis::neuron_models::neuron_models::feagi_legacy::{NMFeagiLegacyDataCorticalProperties, NMFeagiLegacyDataCorticalVariance, NMFeagiLegacyDataNeuronInternal};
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
use connectome_burst::npu_workers::std_single_engine::NeuronProcessorSingleEngineWorkerBuilder;
use connectome_burst::worker_commands::{ConnectomeRequester, NeuralProcessingUnitRequest};
use criterion::{criterion_group, criterion_main, Criterion};
use feagi_basis::neurons::{CorticalAreaNeuronPotential, DimensionalCorticalAreaDimensions};
use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_basis::target_frequency::TargetFrequency;
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

// cargo bench -p connectome-burst --bench burst_loop --features burst-cpu,allow-reshape-edits

type FIQ = FeagiIndexQuantizationLegacy;
type InnerEngine = CPURayonBurstEngine<FIQ, ()>;
type CorticalIndex = EngineCorticalIndex<<FIQ as FeagiIndexQuantization>::CorticalAreaIndexCountQuant>;

/// A single neuron, as power areas have
const POWER_DIMENSIONS: [usize; 4] = [1, 1, 1, 1];
/// Fast enough that the loop never waits for its next tick, so only the work of a pass is measured
const TARGET_FREQUENCY_HERTZ: f64 = 1.0e9;
const VISUALIZATION_FREQUENCY_HERTZ: f64 = 30.0;

//region Probe

/// What the engine measures with. Lives in the worker, so the loop around `run_burst` is measured
/// without being changed
struct Probe {
    requests: Receiver<u64>,
    elapsed: Sender<Duration>,
    /// When the measurement started and how many passes are left to count
    active: Option<(Instant, u64)>,
}

impl Probe {
    /// Called at the entry of every pass. A measurement of n passes runs from the entry of one
    /// pass to the entry of the n-th after it
    fn on_pass_entry(&mut self) {
        match self.active {
            None => {
                if let Ok(passes) = self.requests.try_recv() {
                    self.active = Some((Instant::now(), passes));
                }
            }
            Some((start, remaining)) => {
                if remaining <= 1 {
                    let _ = self.elapsed.send(start.elapsed());
                    self.active = None;
                } else {
                    self.active = Some((start, remaining - 1));
                }
            }
        }
    }
}

/// Handles the benchmark keeps to ask for measurements
struct ProbeHandle {
    requests: Sender<u64>,
    elapsed: Receiver<Duration>,
}

fn probe_pair() -> (Probe, ProbeHandle) {
    let (request_sender, request_receiver) = channel();
    let (elapsed_sender, elapsed_receiver) = channel();
    (
        Probe { requests: request_receiver, elapsed: elapsed_sender, active: None },
        ProbeHandle { requests: request_sender, elapsed: elapsed_receiver },
    )
}

//endregion

//region Engine

struct ProbedEngineInitParameters {
    /// None for no cortical areas at all
    legacy_dimensions: Option<[usize; 4]>,
    probe: Probe,
}

/// Passes everything to the engine it wraps, and only watches the passes
struct ProbedEngine {
    inner: InnerEngine,
    probe: Probe,
}

impl BurstEngineNeuronIo<FIQ> for ProbedEngine {}

impl BurstEngine<FIQ, ()> for ProbedEngine {
    type InitParameters = ProbedEngineInitParameters;
    type InitError = CPURayonBurstEngineInitError;
    type ConnectomeData = <InnerEngine as BurstEngine<FIQ, ()>>::ConnectomeData;
    type ConnectomeAllocator = <InnerEngine as BurstEngine<FIQ, ()>>::ConnectomeAllocator;

    async fn init_burst_engine(parameters: Self::InitParameters, engine_index: BurstEngineIndex, visualization_transmitter: ()) -> Result<Self, Self::InitError> {
        let mut inner = <InnerEngine as BurstEngine<FIQ, ()>>::init_burst_engine(CPURayonBurstEngineInitParameters::default(), engine_index, visualization_transmitter).await?;
        if let Some(legacy_dimensions) = parameters.legacy_dimensions {
            add_power_to_feagi_legacy(&mut inner, legacy_dimensions).await;
        }
        Ok(Self { inner, probe: parameters.probe })
    }

    fn get_connectome_allocator_and_connectome_data(&mut self) -> (&mut Self::ConnectomeAllocator, &mut Self::ConnectomeData) {
        self.inner.get_connectome_allocator_and_connectome_data()
    }

    async fn run_burst(&mut self, send_visualization: bool) {
        self.probe.on_pass_entry();
        self.inner.run_burst(send_visualization).await;
    }
}

//endregion

//region Connectome

fn layout(dimensions: [usize; 4]) -> NeuronLayoutVoxel<FIQ> {
    // X, Y, Z, density
    NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked(dimensions))
}

async fn add_area(engine: &mut InnerEngine, neurogenesis: NMEnum<NMNeurogenesisStorageOrGeneratorTag<FIQ>>) -> CorticalIndex {
    let add = ConnectomeReshapeStepCorticalAreaAdd { cortical_area_neurogenesis: neurogenesis };
    let result: Result<ConnectomeEditResultantEnum<FIQ>, ConnectomeEditError<FIQ>> = engine.run_connectome_edit(add.into()).await;
    match result.unwrap() {
        ConnectomeEditResultantEnum::EditConnectomeStep(ConnectomeReshapeStepResultantEnum::CorticalAreaAdd(added)) => added.new_cortical_index,
        _ => panic!("wrong resultant"),
    }
}

/// A power area mapped all to all onto a Feagi Legacy area, the same as the engine benchmark. Power
/// fires every burst, with enough potential for every Legacy neuron to fire. Having a refractory
/// period of 1 burst, they then do every other one
async fn add_power_to_feagi_legacy(engine: &mut InnerEngine, legacy_dimensions: [usize; 4]) {
    let zero = CorticalAreaNeuronPotential::QUANT_ZERO;

    let power = add_area(engine, NMEnum::ExclusivePower(NMExclusivePowerQuantEnum::Float32(
        NeurogenesisStorageOrGenerator::Generator(NeurogenesisGeneratorUniformDefault {
            universal_properties: NeuronModelUniversalCorticalProperties {
                cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                // Otherwise it would be split over all synapses
                is_psp_uniform: true,
                is_psp_using_neuron_potential: false,
            },
            neuron_layout: layout(POWER_DIMENSIONS),
            cortical_properties: NMExclusivePowerDataCorticalProperties::new(),
            cortical_internal: NMExclusivePowerDataCorticalInternal::new(),
            cortical_variance: NMExclusivePowerDataCorticalVariance::new(),
            neuron_internal: NMExclusivePowerDataNeuronInternal::new(),
        }),
    ))).await;

    // The properties cortical areas of this model are created with by default
    let legacy = add_area(engine, NMEnum::FeagiLegacy(NMFeagiLegacyQuantEnum::Standard32Bit(
        NeurogenesisStorageOrGenerator::Generator(NeurogenesisGeneratorUniformDefault {
            universal_properties: NeuronModelUniversalCorticalProperties {
                cortical_level_psp: CorticalAreaNeuronPotential::QUANT_ONE,
                is_psp_uniform: false,
                is_psp_using_neuron_potential: false,
            },
            neuron_layout: layout(legacy_dimensions),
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
            },
            cortical_internal: Default::default(),
            cortical_variance: NMFeagiLegacyDataCorticalVariance {
                firing_threshold_increment_x: zero,
                firing_threshold_increment_y: zero,
                firing_threshold_increment_z: zero,
            },
            neuron_internal: NMFeagiLegacyDataNeuronInternal { refractory_countdown: Period::QUANT_ONE },
        }),
    ))).await;

    let mapper = ConnectivityRuleMapperAllToAll::init_generator(layout(POWER_DIMENSIONS), layout(legacy_dimensions), ()).unwrap().into_enum();
    let synaptogenesis = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper);
    let add_mapping = ConnectomeReshapeStepVoxelToVoxelMappingEntryAdd {
        source_index: power,
        destination_index: legacy,
        synaptogenesis: SMV2VMultiplierQuantEnum::Float32(synaptogenesis.into_storage_or_generator_enum()).into(),
        delay: SynapticDelay::SHORTEST,
    };
    assert!(engine.run_connectome_edit(add_mapping.into()).await.is_ok());
}

//endregion

/// Whether something asks for the metrics while the loop is measured
#[derive(Clone, Copy)]
enum Asking {
    Never,
    /// A query is always open, and its reply looked for after each pause of this length. The genome manager does so
    /// with 1 ms. With none, the loop gets as many queries as another thread can send
    Every(Duration),
}

/// Asks for the metrics until `stop` is dropped, and gives how many replies came
fn ask_until_stopped(mut requester: ConnectomeRequester<FIQ, SingleEngineIndexing>, pause: Duration, stop: Receiver<()>) -> u64 {
    let mut replies = 0;
    while matches!(stop.try_recv(), Err(TryRecvError::Empty)) {
        if let Ok(Some(_)) = requester.try_take_reply() {
            replies += 1;
        }
        // Errors while the last one is still open
        let _ = requester.try_start_request(NeuralProcessingUnitRequest::ConnectomeEdit(SingleEngineIndexing, ConnectomeEditQueryMetrics.into()));
        if pause.is_zero() {
            core::hint::spin_loop();
        } else {
            std::thread::sleep(pause);
        }
    }
    replies
}

/// Runs one worker with the given connectome for the whole benchmark, then stops and joins it
fn bench_worker(criterion: &mut Criterion, name: &str, legacy_dimensions: Option<[usize; 4]>, asking: Asking) {
    let (probe, handle) = probe_pair();
    let frequency = TargetFrequency::new_from_frequency(TARGET_FREQUENCY_HERTZ).unwrap();
    let builder = NeuronProcessorSingleEngineWorkerBuilder::<FIQ, (), ProbedEngine> {
        initial_target_frequency: frequency,
        initial_visualization_frequency: TargetFrequency::new_from_frequency(VISUALIZATION_FREQUENCY_HERTZ).unwrap(),
        engine_init_parameters: ProbedEngineInitParameters { legacy_dimensions, probe },
        neuron_io: None,
    };
    // Nothing listens to visualization
    let ((_visualization_transmitter, _visualization_receiver), (requester, responder)) = builder.spawn_related_channel_pairs();
    let (mut worker, ()) = builder.build_worker(&FeagiStdThreadSpawner, ((), responder)).unwrap();
    let (stop_asking, stop) = channel();
    let asker = match asking {
        Asking::Never => None,
        Asking::Every(pause) => Some(std::thread::spawn(move || ask_until_stopped(requester, pause, stop))),
    };

    let mut passes_measured = 0;
    let mut group = criterion.benchmark_group("burst_loop");
    group.bench_function(name, |bencher| {
        bencher.iter_custom(|passes| {
            passes_measured += passes;
            handle.requests.send(passes).unwrap();
            handle.elapsed.recv().unwrap()
        });
    });
    group.finish();

    drop(stop_asking);
    if let Some(asker) = asker {
        // Replies also came between the measurements, so this is the most it can have been
        println!("{name}: at most {:.4} queries answered per pass", asker.join().unwrap() as f64 / passes_measured.max(1) as f64);
    }

    block_on_thread(worker.stop()).unwrap();
    worker.join().unwrap();
}

fn bench_burst_loop(criterion: &mut Criterion) {
    let like_the_genome_manager = Asking::Every(Duration::from_millis(1));
    bench_worker(criterion, "empty", None, Asking::Never);
    bench_worker(criterion, "empty_with_queries", None, like_the_genome_manager);
    bench_worker(criterion, "empty_with_constant_queries", None, Asking::Every(Duration::ZERO));
    bench_worker(criterion, "neurons_1k", Some([10, 10, 10, 1]), Asking::Never);
    bench_worker(criterion, "neurons_1m", Some([100, 100, 100, 1]), Asking::Never);
    bench_worker(criterion, "neurons_1m_with_queries", Some([100, 100, 100, 1]), like_the_genome_manager);
}

criterion_group!(benches, bench_burst_loop);
criterion_main!(benches);
