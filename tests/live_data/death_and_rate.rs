//! The Death signal, and agents that want fewer brain frames than there are bursts

use super::*;
use feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use feagi_genome::basis::cortical_area::foundation::signal::{CSTFoundationSignal, CoreSignal};
use feagi_genome::basis::cortical_area::CorticalSubType;
use feagi_genome::data::containers::{GenomeObjectMetadata, GenomeObjectPositioning};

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
    let mut buffer = [0; 64];
    let header = SensorHeader {
        session: sensing.registration().session.get(),
        sequence: 1,
        echo_ms: super::time_now(&sensing),
    };
    let mut writer = FrameWriter::new_sensor(&mut buffer, header).unwrap();
    writer.start_area(area).unwrap();
    writer.write_voxel(0, 100.0).unwrap();
    sensing.send_sensor_frame(writer.finish());
    assert!(hears_of(&moving, number));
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
