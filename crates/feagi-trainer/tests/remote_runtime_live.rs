//! Samples go into a running brain and its answers come back out: the real brain server, started
//! here on free ports, and the runtime a remote run uses.
//!
//! The brain has a Count Input area and a Count Output area, and every voxel of the first drives
//! the same voxel of the second. The frames are made by the Count Input coder. Pleasure drives the last voxel of the output.

use std::net::{SocketAddr, TcpListener};
use std::num::NonZeroU16;
use std::time::{Duration, Instant};

use feagi_basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use feagi_basis::neurons::DimensionalCorticalAreaDimensions;
use feagi_basis::parallelism::block_on_thread;
use feagi_basis::parallelism::feagi_worker::feagi_worker_builder::FeagiWorkerBuilder;
use feagi_basis::parallelism::feagi_worker::worker_internals::worker_spawner_implementation::impl_std::FeagiStdThreadSpawner;
use feagi_basis::target_frequency::TargetFrequency;
use feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use feagi_connectome::connectome_basis::quantization_levels::FeagiIndexQuantizationLegacy;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::first_to_last::ConnectivityRuleMapperFirstToLast;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::projector::ConnectivityRuleMapperProjector;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::connectivity_rules::ConnectivityRuleMapper;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::delay::SynapticDelay;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::float_32::SMV2VMultiplierFloat32Definition;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::implementations::voxel_multiplier::SMV2VMultiplierQuantEnum;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::synaptogenesis::VoxelToVoxelSynaptogenesis;
use feagi_connectome::connectome_basis::synapse_models::voxel_to_voxel::SynapseV2VModelDefinition;
use feagi_core::runtimes::brain_server::designer_brain_server::{DesignerBrainServerWorker, DesignerBrainServerWorkerBuilder};
use feagi_genome::basis::cortical_area::foundation::signal::{CSTFoundationSignal, CoreSignal};
use feagi_genome::basis::cortical_area::CorticalSubType;
use feagi_genome::basis::cortical_mapping::voxel_to_voxel::connectivity_rule::ConnectivityRuleIdentifier;
use feagi_genome::data::containers::{GenomeObjectCoordinate3D, GenomeObjectMetadata, GenomeObjectPositioning};
use feagi_genome::data::genomes::genome_builder::{BrainRegionIDBuilder, GenomeBuilder};
use feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use feagi_interop::transport::rest::server::web_page_access::WebPageAccess;
use feagi_interop::transport::zenoh::zenoh_configuration::ZenohConfigurationBuilder;
use feagi_io_units::{CorticalUnitSpawnRequest, Frames, MotorUnit, PercentageLayout, Placement, SensorUnit, Unit, ValueCount};
use feagi_trainer::binding::{
    AffectChannel, AreaPlace, ClassDecoder, DecoderBindingProfile, DecoderPlugin, FeagiRuntime, RemoteFeagiRuntime, RemoteRuntimeConfig,
    RewardSignal, RewardTargets, VoxelFrame,
};
use feagi_trainer::contracts::prediction_record::{ClassReadout, TypedPrediction};
use feagi_trainer::error::TrainerError;

type Fiq = FeagiIndexQuantizationLegacy;

const BURSTS_PER_SECOND: f64 = 60.0;
const CLASSES: u16 = 3;
const BINS: u32 = 100;

//region Set up

fn count_unit(unit: Unit) -> CorticalUnitSpawnRequest {
    CorticalUnitSpawnRequest::new(unit)
        .with_channels(NonZeroU16::new(CLASSES).unwrap())
        .with_channel_size(0, [1, 1, BINS])
        .unwrap()
}

fn count_input() -> CorticalUnitSpawnRequest {
    count_unit(Unit::Sensor(SensorUnit::CountInput)).with_hold_last_frame(true)
}

fn count_output() -> CorticalUnitSpawnRequest {
    count_unit(Unit::Motor(MotorUnit::CountOutput))
}

/// In the genome, but FEAGI doesn't take changes since the last frame from an agent yet.
fn misc_changes_input() -> CorticalUnitSpawnRequest {
    CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::MiscInput))
        .with_frames(Frames::Incremental)
        .with_channel_size(0, [4, 1, 10])
        .unwrap()
}

fn genome() -> GenomeStorageLiteOrFull<Fiq> {
    let metadata = |name: &str| GenomeObjectMetadata::new(name.to_string(), String::new());
    let mut builder = GenomeBuilder::<Fiq>::init_void(
        metadata("Count in, count out"),
        TargetFrequency::new_from_frequency(BURSTS_PER_SECOND).unwrap(),
        BrainRegionIDBuilder::default(),
    );
    let root = *builder.get_root_region_id();
    let region = builder
        .add_brain_region(
            metadata("Region"),
            GenomeObjectPositioning::default(),
            root,
            BrainRegionIDBuilder::default(),
        )
        .unwrap();
    let mut add = |unit| {
        let origin = GenomeObjectCoordinate3D::new_from_array([0, 0, 0]);
        let added = builder.add_cortical_unit(unit, origin, region).unwrap();
        added.generated_cortical_identifiers()[0]
    };
    let (sensor, motor) = (add(count_input()), add(count_output()));
    add(misc_changes_input());

    let layout = || {
        let size = [usize::from(CLASSES), 1, BINS as usize, 1];
        NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked(size))
    };
    let sensor_to_motor = ConnectivityRuleMapperProjector::init_generator(layout(), layout(), ())
        .unwrap()
        .into_enum();
    let pleasure = CSTFoundationSignal::new_default_spawning_request_for::<Fiq, NMFeagiLegacyQuantStandard32Bit>(CoreSignal::Pleasure);
    let pleasure = builder
        .add_cortical_area_with_spawning_request(metadata("Pleasure"), Default::default(), root, pleasure)
        .unwrap();
    let one_neuron =
        NeuronLayoutVoxel::new_with_writer::<SpatialIndexerWriterIncrementing>(DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([1; 4]));
    let pleasure_to_motor = ConnectivityRuleMapperFirstToLast::init_generator(one_neuron, layout(), ())
        .unwrap()
        .into_enum();
    for (from, rule, mapper) in [
        (sensor, ConnectivityRuleIdentifier::Projector, sensor_to_motor),
        (pleasure, ConnectivityRuleIdentifier::FirstToLast, pleasure_to_motor),
    ] {
        let synapses = SMV2VMultiplierFloat32Definition::default_voxel_to_voxel_synaptogenesis(mapper).into_storage_or_generator_enum();
        builder
            .add_cortical_mapping_entry_voxel_to_voxel(
                from,
                motor,
                rule,
                SMV2VMultiplierQuantEnum::Float32(synapses).into(),
                None,
                SynapticDelay::SHORTEST,
            )
            .unwrap();
    }
    GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite())
}

fn free_address() -> SocketAddr {
    TcpListener::bind("127.0.0.1:0").and_then(|listener| listener.local_addr()).unwrap()
}

fn start_brain(address: SocketAddr) -> DesignerBrainServerWorker {
    let mut zenoh_configuration = ZenohConfigurationBuilder::new();
    zenoh_configuration.set_ws_server_bind(address);
    let builder = DesignerBrainServerWorkerBuilder {
        rest_server_socket: free_address(),
        rest_web_page_access: WebPageAccess::default(),
        zenoh_configuration: zenoh_configuration.build().unwrap(),
        initial_genome: genome(),
        run_seed: 0,
    };
    builder.build_worker(&FeagiStdThreadSpawner, ()).expect("the brain server starts").0
}

fn stop_brain(mut brain: DesignerBrainServerWorker) {
    block_on_thread(brain.stop()).expect("the brain server stops");
    brain.join().expect("the brain server did not panic");
}

/// The timing a run gives, see `RunConfig::execute_remote_with_data_from`.
fn connect(address: SocketAddr, units: Vec<CorticalUnitSpawnRequest>) -> Result<RemoteFeagiRuntime, TrainerError> {
    connect_as("trainer-test", address, units, &[])
}

fn connect_as(
    name: &str,
    address: SocketAddr,
    units: Vec<CorticalUnitSpawnRequest>,
    rewards: &[AffectChannel],
) -> Result<RemoteFeagiRuntime, TrainerError> {
    let burst_period = Duration::from_secs_f64(1.0 / BURSTS_PER_SECOND);
    RemoteFeagiRuntime::connect_and_register(RemoteRuntimeConfig {
        server: address,
        agent_name: name.to_string(),
        units,
        reward_channels: rewards.to_vec(),
        reward_targets: RewardTargets::core_affect(),
        burst_period,
        registration_timeout: burst_period * 200,
        motor_poll_interval: burst_period / 2,
        motor_collect_timeout: burst_period * 60,
    })
}

//endregion

/// One value per class, as the Count Input coder writes them.
fn sample(values: [f32; CLASSES as usize]) -> VoxelFrame {
    let channels = NonZeroU16::new(CLASSES).unwrap();
    let layout = PercentageLayout::new(channels, ValueCount::One, false, Placement::Linear, BINS).unwrap();
    let mut voxels = Vec::new();
    for (channel, value) in values.into_iter().enumerate() {
        layout
            .encode(channel as u16, &[value], |voxel| {
                voxels.push(voxel);
                Ok(())
            })
            .unwrap();
    }
    let mut frame = VoxelFrame::new();
    frame.insert(AreaPlace::first_of(Unit::Sensor(SensorUnit::CountInput), 0), voxels);
    frame
}

fn decode(motor: VoxelFrame) -> (ClassReadout, Vec<f64>) {
    let profile = DecoderBindingProfile {
        cortical_area_id: "count_output".to_string(),
        cortical_name: None,
        class_count: u32::from(CLASSES),
        bins: BINS,
        mask_width: None,
        mask_height: None,
    };
    match ClassDecoder::new().decode(motor, &profile).unwrap() {
        TypedPrediction::Class { readout, scores } => (readout, scores),
        other => panic!("expected a class, got {other:?}"),
    }
}

/// Values of sample `index`: a different class is strongest every time.
fn values(index: usize) -> ([f32; CLASSES as usize], usize) {
    let strongest = index % usize::from(CLASSES);
    let mut values = [0.1, 0.2, 0.3];
    values[strongest] = 0.5 + index as f32 * 0.005;
    (values, strongest)
}

fn assert_answer(runtime: &mut RemoteFeagiRuntime, index: usize) {
    let (sent, strongest) = values(index);
    let motor = runtime.collect_motor().unwrap();
    let (readout, scores) = decode(motor.expect("the brain answers"));
    assert_eq!(readout, ClassReadout::Class(strongest as u32), "sample {index}: {scores:?}");
    for (sent, score) in sent.into_iter().zip(&scores) {
        assert!(
            (f64::from(sent) - score).abs() <= 1.0 / f64::from(BINS),
            "sample {index}: sent {sent}, got {score}"
        );
    }
}

#[test]
fn every_sample_gets_its_own_answer() {
    let address = free_address();
    let brain = start_brain(address);
    let mut runtime = connect(address, vec![count_input(), count_output()]).unwrap();

    let started = Instant::now();
    for index in 0..100 {
        runtime.submit_sensory(sample(values(index).0)).unwrap();
        runtime.step(3).unwrap();
        assert_answer(&mut runtime, index);
    }
    println!("100 samples of 3 bursts took {:?}", started.elapsed());

    // A long train sample that nobody collects: more bursts than the 64 frames that can wait.
    runtime.submit_sensory(sample(values(0).0)).unwrap();
    runtime.step(100).unwrap();
    runtime.submit_sensory(sample(values(1).0)).unwrap();
    runtime.step(3).unwrap();
    assert_answer(&mut runtime, 1);

    // The silence between two samples: one empty output when the firing ends, then nothing.
    runtime.step(5).unwrap();
    assert_eq!(runtime.collect_motor().unwrap(), Some(VoxelFrame::new()));
    assert_eq!(runtime.collect_motor().unwrap(), None);

    runtime.shutdown().unwrap();
    runtime.shutdown().unwrap();
    assert!(runtime.step(1).is_err());
    stop_brain(brain);
}

#[test]
fn a_reward_reaches_the_brain_once() {
    let address = free_address();
    let brain = start_brain(address);
    let mut runtime = connect_as("trainer-test", address, vec![count_input(), count_output()], &[AffectChannel::Pleasure]).unwrap();
    let rewarded = [u32::from(CLASSES) - 1, 0, BINS - 1];
    let place = AreaPlace::first_of(Unit::Motor(MotorUnit::CountOutput), 0);
    let reward = |magnitude| RewardSignal {
        channel: AffectChannel::Pleasure,
        magnitude,
    };
    // How many outputs of the brain show the reward
    let present = |runtime: &mut RemoteFeagiRuntime, index: Option<usize>, rewards: &[RewardSignal]| {
        runtime.submit_reward(rewards).unwrap();
        if let Some(index) = index {
            runtime.submit_sensory(sample(values(index).0)).unwrap();
        }
        let mut shown = 0;
        for _ in 0..4 {
            runtime.step(1).unwrap();
            let motor = runtime.collect_motor().unwrap();
            let voxels = motor.as_ref().and_then(|motor| motor.voxels_of(&place)).unwrap_or_default();
            shown += usize::from(voxels.iter().any(|voxel| voxel.xyz() == rewarded));
        }
        shown
    };
    // Few, as each wait for an output that does not come takes a second
    for index in 0..2 {
        assert_eq!(present(&mut runtime, Some(index), &[]), 0, "sample {index}, no reward");
        assert_eq!(present(&mut runtime, Some(index), &[reward(1.0)]), 1, "sample {index}, with its frame");
        assert_eq!(present(&mut runtime, None, &[reward(0.5), reward(0.5)]), 1, "sample {index}, in silence");
    }
    assert_eq!(runtime.rewards_lost(), 0);
    runtime.shutdown().unwrap();
    stop_brain(brain);
}

#[test]
fn a_brain_that_stops_ends_the_run() {
    let address = free_address();
    let brain = start_brain(address);
    let mut runtime = connect(address, vec![count_input(), count_output()]).unwrap();
    runtime.step(1).unwrap();
    stop_brain(brain);
    let error = runtime.step(100).unwrap_err();
    assert!(error.to_string().contains("FEAGI"), "{error}");
}

#[test]
fn what_this_feagi_cannot_do_is_refused_before_the_run() {
    let address = free_address();
    let brain = start_brain(address);

    let error = connect(address, vec![misc_changes_input(), count_output()])
        .err()
        .expect("a misc unit is refused");
    println!("misc unit: {error}");
    assert!(error.to_string().contains("MiscInput"), "{error}");

    let error = connect_as("trainer-test", address, vec![count_input()], &[AffectChannel::Pain])
        .err()
        .expect("this genome has no Pain area");
    println!("reward area: {error}");
    assert!(error.to_string().contains("stimulated area 0"), "{error}");
    stop_brain(brain);
}

#[test]
fn a_sensor_another_program_feeds_is_refused_until_it_leaves() {
    let address = free_address();
    let brain = start_brain(address);
    let units = || vec![count_input(), count_output()];

    let mut other = connect_as("other-program", address, units(), &[]).unwrap();
    let error = connect(address, units()).err().expect("the sensor is in use");
    println!("sensor in use: {error}");
    let text = error.to_string();
    assert!(
        text.contains("The program \"other-program\" already feeds this run's input (Count Input, unit 0)"),
        "{text}"
    );
    assert!(text.contains("Stop that program, or give the run its own input area."), "{text}");
    other.step(1).unwrap();

    other.shutdown().unwrap();
    connect(address, units()).unwrap().shutdown().unwrap();
    stop_brain(brain);
}
