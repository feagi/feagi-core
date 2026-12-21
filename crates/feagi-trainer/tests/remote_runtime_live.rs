//! Samples go into a running brain and its answers come back out: the real brain server, started
//! here on free ports, and the runtime a remote run uses.
//!
//! The brain has a Count Input area and a Count Output area, and every voxel of the first drives
//! the same voxel of the second. The frames are made by the Count Input coder. Pleasure drives the last voxel of the output.

use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::num::NonZeroU16;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::thread;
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
use feagi_pns::connection::Connection;
use feagi_pns::frames::{BrainHeader, FrameAreas};
use feagi_pns::registration::FeagiAgentIdentifier;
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
    start_brain_with_rest(address, free_address())
}

fn start_brain_with_rest(address: SocketAddr, rest_address: SocketAddr) -> DesignerBrainServerWorker {
    let mut zenoh_configuration = ZenohConfigurationBuilder::new();
    zenoh_configuration.set_ws_server_bind(address);
    let builder = DesignerBrainServerWorkerBuilder {
        rest_server_socket: rest_address,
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

/// The strongest value of a sample is in a bin below this one, the others are above. Bin 0 is the highest value.
const WEAK_BINS: u32 = BINS * 6 / 10;

/// The voxel of the output that Pleasure drives. No sample reaches it.
const REWARDED: [u32; 3] = [CLASSES as u32 - 1, 0, BINS - 1];

fn reward(magnitude: f64) -> RewardSignal {
    RewardSignal {
        channel: AffectChannel::Pleasure,
        magnitude,
    }
}

fn connect_with_rewards(address: SocketAddr) -> RemoteFeagiRuntime {
    connect_as("trainer-test", address, vec![count_input(), count_output()], &[AffectChannel::Pleasure]).unwrap()
}

/// What a burst put out: a reward, the strongest class of a sample, or both.
struct Output {
    burst: u32,
    is_rewarded: bool,
    class: Option<usize>,
}

/// Reads the output of every burst from a connection of its own, as the runtime only keeps the
/// newest one.
struct Onlooker {
    outputs: Receiver<Output>,
}

impl Onlooker {
    fn start(address: SocketAddr) -> Self {
        let mut network = ZenohConfigurationBuilder::new();
        network.set_ws_client_target(address);
        let name = FeagiAgentIdentifier::try_new("onlooker").unwrap();
        let units = heapless::Vec::from_slice(&[count_output()]).unwrap();
        let connection = Connection::open(network.build().unwrap(), &name, &units, &heapless::Vec::new()).unwrap();
        let (sender, outputs) = channel();
        thread::spawn(move || {
            let size = connection.registration().areas[0].size;
            let read = |header: BrainHeader, areas: FrameAreas<'_>| {
                let mut output = Output {
                    burst: header.burst,
                    is_rewarded: false,
                    class: None,
                };
                for voxel in areas.flat_map(|area| area.voxels_in(size)) {
                    let [class, _, bin] = voxel.xyz();
                    if voxel.xyz() == REWARDED {
                        output.is_rewarded = true;
                    } else if bin < WEAK_BINS {
                        output.class = Some(class as usize);
                    }
                }
                output
            };
            loop {
                match connection.read_next(read) {
                    Ok(Some(output)) => {
                        // The test has ended
                        if sender.send(output).is_err() {
                            return connection.close();
                        }
                    }
                    Ok(None) => thread::sleep(Duration::from_millis(1)),
                    Err(_closed) => return,
                }
            }
        });
        Self { outputs }
    }

    /// The class of the sample next to each reward since this was last asked, in order.
    fn rewarded_classes(&self) -> Vec<usize> {
        // For what is still on its way
        thread::sleep(Duration::from_millis(500));
        let outputs: Vec<_> = self.outputs.try_iter().collect();
        let samples = || outputs.iter().filter_map(|output| output.class.map(|class| (output.burst, class)));
        let rewards = outputs.iter().filter(|output| output.is_rewarded);
        rewards
            .map(|reward| samples().min_by_key(|(burst, _)| burst.abs_diff(reward.burst)).expect("a sample").1)
            .collect()
    }
}

/// Presents sample `index` for three bursts, then silence, so that it is clear what a reward belongs to.
fn present(runtime: &mut RemoteFeagiRuntime, index: usize) {
    runtime.submit_sensory(sample(values(index).0)).unwrap();
    present_submitted(runtime);
}

fn present_submitted(runtime: &mut RemoteFeagiRuntime) {
    runtime.step(3).unwrap();
    runtime.step(12).unwrap();
}

#[test]
fn a_reward_reaches_the_brain_once() {
    let address = free_address();
    let brain = start_brain(address);
    let onlooker = Onlooker::start(address);
    let mut runtime = connect_with_rewards(address);
    for index in 0..9 {
        if index % 2 == 0 {
            runtime.submit_reward(&[reward(0.5), reward(0.5)]).unwrap();
        }
        present(&mut runtime, index);
    }
    assert_eq!(onlooker.rewarded_classes(), [0, 2, 1, 0, 2]);

    // In the silence after a sample
    runtime.submit_reward(&[reward(1.0)]).unwrap();
    runtime.step(3).unwrap();
    present(&mut runtime, 0);
    assert_eq!(onlooker.rewarded_classes().len(), 1);
    assert_eq!(runtime.rewards_unconfirmed(), 0);
    runtime.shutdown().unwrap();
    stop_brain(brain);
}

#[test]
fn the_last_reward_of_a_run_is_given() {
    let address = free_address();
    let brain = start_brain(address);
    let onlooker = Onlooker::start(address);
    let mut runtime = connect_with_rewards(address);
    present(&mut runtime, 1);
    runtime.submit_reward(&[reward(1.0)]).unwrap();
    runtime.deliver_waiting_rewards().unwrap();
    assert_eq!(runtime.rewards_unconfirmed(), 0);

    // Seen before the next one, as Pleasure can't fire in two bursts in a row
    assert_eq!(onlooker.rewarded_classes().len(), 1);
    // Its frame was sent, but no step followed
    runtime.submit_reward(&[reward(1.0)]).unwrap();
    runtime.submit_sensory(sample(values(2).0)).unwrap();
    runtime.deliver_waiting_rewards().unwrap();
    assert_eq!(runtime.rewards_unconfirmed(), 0);

    // Nothing waits any more
    runtime.deliver_waiting_rewards().unwrap();
    runtime.shutdown().unwrap();
    assert_eq!(onlooker.rewarded_classes().len(), 1);
    stop_brain(brain);
}

//region A bad connection

/// A WebSocket connection to the brain that can lose or hold back what the Trainer sends.
#[derive(Default)]
struct BadConnection {
    loses: AtomicBool,
    holds: AtomicBool,
    lost: AtomicU32,
}

impl BadConnection {
    /// Passes one connection on until one side closes it.
    fn run(&self, listener: &TcpListener, brain: SocketAddr) {
        let (mut trainer, _) = listener.accept().unwrap();
        let mut brain = TcpStream::connect(brain).unwrap();
        trainer.set_nodelay(true).unwrap();
        brain.set_nodelay(true).unwrap();
        let (mut from_brain, mut to_trainer) = (brain.try_clone().unwrap(), trainer.try_clone().unwrap());
        thread::scope(|scope| {
            scope.spawn(move || {
                let _ = io::copy(&mut from_brain, &mut to_trainer);
                let _ = to_trainer.shutdown(Shutdown::Both);
            });
            // Fails when the connection ends
            let _ = self.pass_on(&mut trainer, &mut brain);
            let _ = brain.shutdown(Shutdown::Both);
        });
    }

    fn pass_on(&self, trainer: &mut TcpStream, brain: &mut TcpStream) -> io::Result<()> {
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            request.push(read_bytes(trainer, 1)?[0]);
        }
        brain.write_all(&request)?;
        loop {
            // One WebSocket message: kind, length in 7, 16 or 64 bits, mask, content
            let mut message = read_bytes(trainer, 2)?;
            let long_length = match message[1] & 0x7f {
                126 => read_bytes(trainer, 2)?,
                127 => read_bytes(trainer, 8)?,
                _ => Vec::new(),
            };
            let length = match long_length.len() {
                0 => usize::from(message[1] & 0x7f),
                _ => long_length.iter().fold(0, |length, byte| length << 8 | usize::from(*byte)),
            };
            message.extend(long_length);
            message.extend(read_bytes(trainer, length + 4)?);
            let was_held = self.holds.load(Ordering::Relaxed);
            while self.holds.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(1));
            }
            if self.loses.load(Ordering::Relaxed) {
                self.lost.fetch_add(1, Ordering::Relaxed);
            } else {
                brain.write_all(&message)?;
            }
            if was_held {
                // So that its copies come some bursts later. In the same burst nobody could tell them apart
                thread::sleep(Duration::from_millis(100));
            }
        }
    }

    /// Loses what `send` sends.
    fn lose(&self, send: impl FnOnce()) {
        let lost = self.lost.load(Ordering::Relaxed);
        self.loses.store(true, Ordering::Relaxed);
        send();
        let started = Instant::now();
        while self.lost.load(Ordering::Relaxed) == lost {
            assert!(started.elapsed() < Duration::from_secs(10), "nothing was sent");
            thread::sleep(Duration::from_millis(1));
        }
        self.loses.store(false, Ordering::Relaxed);
    }
}

fn read_bytes(stream: &mut TcpStream, count: usize) -> io::Result<Vec<u8>> {
    let mut bytes = vec![0; count];
    stream.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// Runs `test` with a runtime that is connected through a [`BadConnection`].
fn with_bad_connection(test: impl FnOnce(&BadConnection, &Onlooker, &mut RemoteFeagiRuntime)) {
    let address = free_address();
    let brain = start_brain(address);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let connection = BadConnection::default();
    let onlooker = Onlooker::start(address);
    thread::scope(|scope| {
        scope.spawn(|| connection.run(&listener, address));
        let mut runtime = connect_with_rewards(listener.local_addr().unwrap());
        test(&connection, &onlooker, &mut runtime);
        runtime.shutdown().unwrap();
    });
    stop_brain(brain);
}

#[test]
fn a_reward_whose_frame_got_lost_is_given_once() {
    with_bad_connection(|connection, onlooker, runtime| {
        for index in 0..6 {
            if index % 2 == 0 {
                connection.lose(|| {
                    runtime.submit_reward(&[reward(1.0)]).unwrap();
                    runtime.submit_sensory(sample(values(index).0)).unwrap();
                });
                present_submitted(runtime);
            } else {
                present(runtime, index);
            }
        }
        assert_eq!(onlooker.rewarded_classes(), [0, 2, 1]);

        // The next sample waits for the reward, also if nobody made a step in between
        connection.lose(|| {
            runtime.submit_reward(&[reward(1.0)]).unwrap();
            runtime.submit_sensory(sample(values(0).0)).unwrap();
        });
        present(runtime, 1);
        assert_eq!(onlooker.rewarded_classes(), [0]);
        assert_eq!(runtime.rewards_unconfirmed(), 0);
    });
}

#[test]
fn a_reward_whose_frame_is_late_is_given_once() {
    with_bad_connection(|connection, onlooker, runtime| {
        for index in 0..6 {
            if index % 2 == 0 {
                connection.holds.store(true, Ordering::Relaxed);
                runtime.submit_reward(&[reward(1.0)]).unwrap();
                runtime.submit_sensory(sample(values(index).0)).unwrap();
                thread::scope(|scope| {
                    // 24 bursts, enough for several copies
                    scope.spawn(|| {
                        thread::sleep(Duration::from_millis(400));
                        connection.holds.store(false, Ordering::Relaxed);
                    });
                    present_submitted(runtime);
                });
            } else {
                present(runtime, index);
            }
        }
        assert_eq!(onlooker.rewarded_classes(), [0, 2, 1]);
        assert_eq!(runtime.rewards_unconfirmed(), 0);
    });
}

//endregion

/// `pause` or `resume`
fn control_bursts(rest_address: SocketAddr, action: &str) {
    let body = format!(r#"{{"action":"{action}"}}"#);
    let mut stream = TcpStream::connect(rest_address).unwrap();
    write!(
        stream,
        "POST /v1/burst_engine/control HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
}

#[test]
fn a_reward_sent_in_a_pause_is_unconfirmed_and_not_given_later() {
    /// Long enough for the brain to throw away what came in the pause
    const PAUSE: Duration = Duration::from_millis(500);
    let (address, rest_address) = (free_address(), free_address());
    let brain = start_brain_with_rest(address, rest_address);
    let onlooker = Onlooker::start(address);
    let mut runtime = connect_with_rewards(address);
    present(&mut runtime, 0);

    // Steps go on in the pause, and the next sample starts after it
    control_bursts(rest_address, "pause");
    thread::sleep(PAUSE);
    runtime.submit_reward(&[reward(1.0)]).unwrap();
    runtime.submit_sensory(sample(values(0).0)).unwrap();
    runtime.step(1).unwrap();
    assert_eq!(runtime.rewards_unconfirmed(), 1);
    thread::sleep(PAUSE);
    control_bursts(rest_address, "resume");
    present(&mut runtime, 1);
    assert_eq!(runtime.rewards_unconfirmed(), 1);

    // The step begins after the pause. FEAGI had the frame, so it refuses the copy
    control_bursts(rest_address, "pause");
    thread::sleep(PAUSE);
    runtime.submit_reward(&[reward(1.0)]).unwrap();
    runtime.submit_sensory(sample(values(2).0)).unwrap();
    thread::sleep(PAUSE);
    control_bursts(rest_address, "resume");
    thread::sleep(PAUSE);
    runtime.step(3).unwrap();
    assert_answer(&mut runtime, 2);
    assert_eq!(runtime.rewards_unconfirmed(), 2);
    assert!(onlooker.rewarded_classes().is_empty());

    // The last one of a run doesn't wait for the pause to end
    control_bursts(rest_address, "pause");
    thread::sleep(PAUSE);
    runtime.submit_reward(&[reward(1.0)]).unwrap();
    runtime.deliver_waiting_rewards().unwrap();
    assert_eq!(runtime.rewards_unconfirmed(), 3);
    thread::sleep(PAUSE);
    control_bursts(rest_address, "resume");

    // The next one is given as always
    runtime.submit_reward(&[reward(1.0)]).unwrap();
    present(&mut runtime, 3);
    assert_eq!(onlooker.rewarded_classes(), [0]);
    assert_eq!(runtime.rewards_unconfirmed(), 3);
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
