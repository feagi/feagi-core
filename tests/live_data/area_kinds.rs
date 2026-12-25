//! Sensors other than percentages: every voxel comes with a strength, and the neuron decides if that is enough

use super::genome::connected_genome;
use super::*;
use feagi_genome::basis::cortical_unit::{Frames, MotorUnit};
use feagi_agent_loop::frames::{AREA_HEADER_BYTES, SENSOR_HEADER_BYTES, VOXEL_BYTES};

/// An area of a sensor, and strengths that do and don't reach the servo behind it
#[derive(Clone)]
struct SensorArea {
    /// Along one line, as a servo drives the same number of voxels
    voxels: u32,
    fires: f32,
    is_too_weak: f32,
}

const PICTURE: SensorArea = SensorArea {
    voxels: 3,
    fires: 200.0,
    is_too_weak: 100.0,
};
const MISCELLANEOUS: SensorArea = SensorArea {
    voxels: 8,
    fires: 1.0,
    is_too_weak: 0.4,
};
/// Its neurons fire with almost any strength, but only pass that strength on, and a servo needs 1
const SMALL_VALUES: SensorArea = SensorArea {
    voxels: 1,
    fires: 1.0,
    is_too_weak: 0.5,
};
const PARTS_OF_SEGMENTED_VISION: u8 = 9;

fn sensor(kind: SensorUnit, areas: u8, area: &SensorArea) -> CorticalUnitSpawnRequest {
    (0..areas).fold(CorticalUnitSpawnRequest::new(Unit::Sensor(kind)), |unit, number| {
        unit.with_channel_size(number, [1, 1, area.voxels]).expect("the unit has this area")
    })
}

/// Every kind of sensor with a strength, and each of its areas
fn sensors() -> [(CorticalUnitSpawnRequest, Vec<SensorArea>); 5] {
    [
        (sensor(SensorUnit::SimpleVision, 1, &PICTURE), vec![PICTURE]),
        (
            sensor(SensorUnit::SegmentedVision, PARTS_OF_SEGMENTED_VISION, &PICTURE),
            vec![PICTURE; usize::from(PARTS_OF_SEGMENTED_VISION)],
        ),
        (sensor(SensorUnit::MiscInput, 1, &MISCELLANEOUS), vec![MISCELLANEOUS]),
        (sensor(SensorUnit::DepthMap, 1, &SMALL_VALUES), vec![SMALL_VALUES]),
        (sensor(SensorUnit::ObjectSegmentationInput, 1, &SMALL_VALUES), vec![SMALL_VALUES]),
    ]
}

fn servo_of(group: usize, voxels: u32) -> CorticalUnitSpawnRequest {
    CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PositionalServo))
        .with_group(group as u16)
        .with_channel_size(0, [1, 1, voxels])
        .expect("a servo has an area 0")
}

pub fn frame_of(connection: &Connection, sequence: u32, areas: &[(usize, Vec<(u32, f32)>)]) -> Vec<u8> {
    let voxels = areas.iter().map(|(_, voxels)| voxels.len()).sum::<usize>();
    let mut buffer = vec![0; SENSOR_HEADER_BYTES + areas.len() * AREA_HEADER_BYTES + voxels * VOXEL_BYTES];
    let header = SensorHeader {
        session: connection.registration().session.get(),
        sequence,
        echo_ms: super::time_now(connection),
    };
    let mut writer = FrameWriter::new_sensor(&mut buffer, header).unwrap();
    for (number, voxels) in areas {
        writer.start_area(*number as u16).unwrap();
        for (place, strength) in voxels {
            writer.write_voxel(*place, *strength).unwrap();
        }
    }
    writer.finish().to_vec()
}

/// What fired in the burst after the one that used the frame: the numbers of the areas, and the places and strengths in them
pub fn fired_after(connection: &Connection, sequence: u32) -> Vec<(usize, Vec<(u32, f32)>)> {
    let start = Instant::now();
    let mut used_in = None;
    while start.elapsed() < LIMIT {
        let next = connection.read_next(|header, areas| {
            assert_eq!(header.refused, None);
            let fired = areas.map(|area| (usize::from(area.number), area.voxels().collect())).collect();
            (header.burst, header.newest_sensor_frame, fired)
        });
        match next.expect("connected") {
            Some((burst, _, fired)) if used_in.is_some_and(|used_in: u32| burst == used_in.wrapping_add(DELAY)) => return fired,
            Some((burst, newest, _)) if newest == Some(sequence) && used_in.is_none() => used_in = Some(burst),
            Some(_) => {}
            None => std::thread::sleep(Duration::from_millis(1)),
        }
    }
    panic!("frame {sequence} was not used");
}

#[test]
fn a_sensor_with_strengths_fires_where_they_are_enough() {
    let (sensors, areas): (Vec<_>, Vec<_>) = sensors().into_iter().unzip();
    let areas: Vec<SensorArea> = areas.into_iter().flatten().collect();
    let servos = areas.iter().enumerate().map(|(group, area)| servo_of(group, area.voxels));
    let units: Vec<_> = sensors.into_iter().chain(servos).collect();
    // The first of the three areas of a servo
    let target_of = |sensor: usize| areas.len() + 3 * sensor;
    let connections: Vec<_> = (0..areas.len()).map(|sensor| (sensor, target_of(sensor))).collect();

    let address = free_address();
    let brain = start_brain_with_genome(address, free_address(), connected_genome(BURSTS_PER_SECOND, &units, &connections));
    let body = connection(address, "strengths", &units).unwrap();

    let all = |strength: fn(&SensorArea) -> f32| -> Vec<_> {
        let last_voxel = |area: &SensorArea| vec![(area.voxels - 1, strength(area))];
        areas.iter().map(last_voxel).enumerate().collect()
    };
    body.send_sensor_frame(&frame_of(&body, 1, &all(|area| area.is_too_weak)));
    assert_eq!(fired_after(&body, 1), []);
    body.send_sensor_frame(&frame_of(&body, 2, &all(|area| area.fires)));
    let mut fired = fired_after(&body, 2);
    fired.sort_by_key(|(area, _)| *area);
    let expected: Vec<_> = areas
        .iter()
        .enumerate()
        .map(|(sensor, area)| (target_of(sensor), vec![(area.voxels - 1, 1.0)]))
        .collect();
    assert_eq!(fired, expected);
    body.close();
    stop_brain(brain);
}

#[test]
fn a_second_program_is_refused_for_every_kind_of_sensor() {
    let units = sensors().map(|(unit, _)| unit);
    let address = free_address();
    let brain = start_brain_with_genome(address, free_address(), connected_genome(BURSTS_PER_SECOND, &units, &[]));
    let first = connection(address, "first", &units).unwrap();
    for unit in units {
        let refused = connection(address, "second", &[unit]).err().expect("the sensor is in use");
        assert!(
            matches!(&refused, ConnectionError::Refused(RegistrationRefusal::SensorInUse { unit: 0, area: 0, used_by }) if *used_by == Some(id("first"))),
            "{refused}"
        );
    }
    first.close();
    stop_brain(brain);
}

/// They need rules for frames that come together, or for how their values are written, which are not there yet
#[test]
fn units_that_can_not_be_connected_yet_are_refused() {
    let of = |kind| CorticalUnitSpawnRequest::new(Unit::Sensor(kind));
    let motor = |kind| CorticalUnitSpawnRequest::new(Unit::Motor(kind));
    let units = [
        of(SensorUnit::MiscInput).with_frames(Frames::Incremental),
        of(SensorUnit::SimpleVision).with_frames(Frames::Incremental),
        of(SensorUnit::DigitalGpio),
        of(SensorUnit::TextInput),
        of(SensorUnit::AudioInput),
        of(SensorUnit::MidiInput),
        motor(MotorUnit::MiscOutput).with_frames(Frames::Incremental),
        motor(MotorUnit::SimpleVisionOutput).with_frames(Frames::Incremental),
        motor(MotorUnit::TextOutput),
        motor(MotorUnit::PoseEstimation),
        motor(MotorUnit::AudioOutput),
        motor(MotorUnit::MidiOutput),
        motor(MotorUnit::DigitalGpioOutput),
    ];
    let address = free_address();
    let brain = start_brain_with_genome(address, free_address(), connected_genome(BURSTS_PER_SECOND, &units, &[]));
    for unit in units {
        let refused = connection(address, "early", &[unit]).err().expect("not supported yet");
        assert!(
            matches!(
                refused,
                ConnectionError::Refused(RegistrationRefusal::NotSupportedYet { unit: 0, area: 0 })
            ),
            "{refused}"
        );
    }
    stop_brain(brain);
}

/// Every voxel of a colour picture, and of the nine parts of a camera
#[test]
fn whole_pictures_arrive() {
    let units = [SensorUnit::SimpleVision, SensorUnit::SegmentedVision].map(|kind| CorticalUnitSpawnRequest::new(Unit::Sensor(kind)));
    let address = free_address();
    let brain = start_brain_with_genome(address, free_address(), connected_genome(BURSTS_PER_SECOND, &units, &[]));
    let camera = connection(address, "camera", &units).unwrap();
    let whole: Vec<_> = camera
        .registration()
        .areas
        .iter()
        .map(|area| (0..area.size.iter().product()).map(|place| (place, PICTURE.fires)).collect())
        .enumerate()
        .collect();
    let frame = frame_of(&camera, 1, &whole);
    assert!(frame.len() > 800_000, "{} bytes", frame.len());
    camera.send_sensor_frame(&frame);
    fired_after(&camera, 1);
    camera.close();
    stop_brain(brain);
}
