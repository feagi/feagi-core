//! The Death signal, and agents that want fewer brain frames than there are bursts

use super::slow_genome_manager::Stand;
use super::*;
use crate::basis::collections::spatial::writer::SpatialIndexerWriterIncrementing;
use crate::basis::neurons::DimensionalCorticalAreaDimensions;
use crate::basis::parallelism::feagi_channel::base_channels::base_channels::FeagiChannelTransmitter;
use crate::basis::quantization::quantizable::QuantizedElementBase;
use crate::basis::voxels::CorticalAreaVoxelCoordinates;
use crate::feagi_connectome::connectome_basis::neuron_layout::voxel::NeuronLayoutVoxel;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::feagi_connectome::connectome_burst::burst_basis::neuron_io::{BurstLoopState, BurstOutputArea};
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::feagi_genome::basis::cortical_area::foundation::signal::{CSTFoundationSignal, CoreSignal};
use crate::feagi_genome::basis::cortical_area::CorticalSubType;
use crate::feagi_genome::data::containers::{GenomeObjectMetadata, GenomeObjectPositioning};

const DEATH: CorticalIdBytes = *b"___death";

/// The sensor to motor brain with a Death area
fn mortal_brain(zenoh_address: SocketAddr) -> DesignerBrainServerWorker {
    let (mut builder, _) = genome::connected_builder(BURSTS_PER_SECOND, &[proximity(), count_motor()], &[(0, 1)]);
    let root = *builder.get_root_region_id();
    builder
        .add_cortical_area_with_spawning_request(
            GenomeObjectMetadata::new("Death".to_string(), String::new()),
            GenomeObjectPositioning::default(),
            root,
            CSTFoundationSignal::new_default_spawning_request_for::<Fiq, NMFeagiLegacyQuantStandard32Bit>(CoreSignal::Death),
        )
        .expect("a genome can have a Death area");
    let genome = GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite());
    start_brain_with_genome(zenoh_address, free_address(), genome)
}

/// If any of the next frames says that the area of this number fired
fn hears_of(connection: &Connection, number: u16) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(500) {
        let read = connection.read_next(|_, mut areas| areas.any(|area| area.number == number));
        match read.expect("connected") {
            Some(true) => return true,
            Some(false) => {}
            None => std::thread::sleep(Duration::from_millis(1)),
        }
    }
    false
}

/// Sends one signal to the Death area and waits until the agent with a motor hears of it. False if the brain refused the
/// signal as too old, as it does with one that says it is `age_ms` old. Panics if the news doesn't come although the signal
/// wasn't refused, and says if the brain used it.
/// Can't see one case: a late burst uses the signal, which then counts as too old, and the news of that death gets lost
fn fire_death_once(moving: &Connection, number: u16, sensing: &Connection, area: u16, sequence: u32, age_ms: u32) -> bool {
    let mut buffer = [0; 64];
    let header = SensorHeader {
        session: sensing.registration().session.get(),
        sequence,
        echo_ms: super::time_now(sensing).wrapping_sub(age_ms),
    };
    let mut writer = FrameWriter::new_sensor(&mut buffer, header).unwrap();
    writer.start_area(area).unwrap();
    writer.write_voxel(0, 100.0).unwrap();
    sensing.send_sensor_frame(writer.finish());

    let (start, mut was_used, mut refused_at) = (Instant::now(), false, None::<Instant>);
    while start.elapsed() < LIMIT {
        if moving.read_next(|_, mut areas| areas.any(|area| area.number == number)).expect("connected") == Some(true) {
            return true;
        }
        if let Some((refused, used)) = sensing.read_next(|header, _| (header.refused, header.sensor_note.used())).expect("connected") {
            was_used |= used == Some(sequence);
            match refused {
                // Said again with every brain frame until a newer signal is used
                Some((of, FrameError::TooOld)) if of == sequence => _ = refused_at.get_or_insert_with(Instant::now),
                Some((of, FrameError::TooOld)) if of < sequence => {}
                Some(other) => panic!("the signal was refused: {other:?}"),
                None => {}
            }
        }
        // One that a late burst used is refused as well, and the news of it still comes
        if refused_at.is_some_and(|at| at.elapsed() > Duration::from_secs(1)) {
            assert!(!was_used, "signal {sequence} was used, but the agent with a motor never heard of the death");
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let taken = if was_used { "was used by the brain" } else { "was neither used nor refused, so it got lost on the way" };
    panic!("the agent with a motor never heard of the death; signal {sequence} {taken}");
}

#[test]
fn only_an_agent_with_a_motor_hears_that_the_brain_died() {
    let address = free_address();
    let brain = mortal_brain(address);
    let moving = connection(address, "moving", &[count_motor()]).unwrap();
    let sensing = stimulating_connection(address, "sensing", &[proximity()], &[DEATH]).unwrap();
    assert!(moving.registration().has_death_signal);
    assert!(!sensing.registration().has_death_signal);
    let number = moving.registration().number_of_death_signal().unwrap();
    assert!(!hears_of(&moving, number), "nothing fired it yet");

    let area = sensing.registration().number_of_stimulated_area(0).unwrap();
    // Only one that the brain refused for its age may be sent again. After any other, the news has to come
    assert!(!fire_death_once(&moving, number, &sensing, area, 1, 1000), "a signal of a second ago is too old");
    let mut refusals = 0;
    while !fire_death_once(&moving, number, &sensing, area, refusals + 2, 0) {
        refusals += 1;
        assert!(refusals < 5, "every one of {refusals} signals was refused as too old");
    }
    // Its frames have no areas at all
    for number in 0..=area + 1 {
        assert!(!hears_of(&sensing, number));
    }

    moving.close();
    sensing.close();
    stop_brain(brain);
}

#[test]
fn half_the_burst_rate_gives_a_frame_every_second_burst() {
    let address = free_address();
    let brain = start_brain(address);
    let mut agent = new_agent(address, "slow");
    agent.set_motor_rate(Some((BURSTS_PER_SECOND / 2.0) as f32));
    let mut last = next_burst(&mut agent).burst;
    let mut gaps = Vec::new();
    for _ in 0..40 {
        let burst = next_burst(&mut agent).burst;
        gaps.push(burst.wrapping_sub(last));
        last = burst;
    }
    // A frame can get lost on the way, but none comes in between
    assert!(gaps.iter().all(|gap| gap % 2 == 0), "{gaps:?}");
    assert!(gaps.iter().filter(|gap| **gap == 2).count() > 30, "{gaps:?}");
    agent.disconnect();
    stop_brain(brain);
}

#[test]
fn a_motor_rate_above_the_burst_rate_or_of_zero_is_refused() {
    let address = free_address();
    let brain = start_brain(address);
    let units = heapless::Vec::from_slice(&[count_motor()]).unwrap();
    let open = |rate: f64| Connection::open_with_motor_rate(network(address), &id("rate"), &units, &heapless::Vec::new(), Some(rate as f32));
    for rate in [BURSTS_PER_SECOND * 2.0, 0.0, -1.0, f64::NAN] {
        let refused = matches!(open(rate), Err(ConnectionError::Refused(RegistrationRefusal::MotorRateRefused)));
        assert!(refused, "{rate}");
    }
    open(BURSTS_PER_SECOND).expect("the burst rate itself").close();
    stop_brain(brain);
}

/// A Death fires once, in a burst whose areas the agent doesn't get: left out by its motor rate, or held back after a
/// standstill. The next frame with areas says it, once
#[test]
fn a_death_in_a_burst_without_areas_is_said_with_the_next_ones() {
    const DEATH_IN_ENGINE: u32 = 1;
    let stand = Stand::start(4);
    let units = [count_motor()];
    let address = stand.address;
    let agent = std::thread::spawn(move || {
        let asked = heapless::Vec::from_slice(&[count_motor()]).unwrap();
        Connection::open_with_motor_rate(network(address), &id("slow"), &asked, &heapless::Vec::new(), Some(5.0)).expect("registered")
    });
    stand.answer_with_death(&units, 30.0, Some(DEATH_IN_ENGINE));
    let link = agent.join().expect("the agent");
    let death = link.registration().number_of_death_signal().expect("a Death signal");
    std::thread::sleep(Duration::from_millis(100));

    let mut burst = 0;
    // Runs 12 bursts, 2 frames with areas at least. Says how many frames had the Death
    let mut run = |dies_in: u32| {
        let mut said = 0;
        for step in 0..12 {
            burst += 1;
            {
                let mut output = stand.burst_loop.output.try_send_ref().expect("room");
                output.state = BurstLoopState::Running;
                output.burst = burst;
                output.time_between_bursts = Duration::from_secs(1) / 30;
                output.areas.clear();
                output.fired.clear();
                output.charges.clear();
                if step == dies_in {
                    let layout = NeuronLayoutVoxel::<Fiq>::new_with_writer::<SpatialIndexerWriterIncrementing>(
                        DimensionalCorticalAreaDimensions::new_from_usizes_unchecked([1, 1, 1, 1]),
                    );
                    let at = CorticalAreaVoxelCoordinates::new_from_usizes_unchecked([0, 0, 0]);
                    output.fired.push(layout.voxel_neuron_to_index(&at, QuantizedElementBase::QUANT_ZERO));
                    output.areas.push(BurstOutputArea {
                        area: EngineCorticalIndex::new(DEATH_IN_ENGINE),
                        number_fired: 1,
                        has_charges: false,
                    });
                }
            }
            std::thread::sleep(Duration::from_millis(30));
            while let Some(dead) = link.read_next(|_, mut areas| areas.any(|area| area.number == death)).expect("open") {
                said += u32::from(dead);
            }
        }
        said
    };
    assert_eq!(run(u32::MAX), 0);
    // Left out by the motor rate: bursts 2 to 6 of every 6 have no frame
    assert_eq!(run(1), 1);
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(run(0), 1, "held back after the standstill");
    link.close();
    stand.stop();
}
