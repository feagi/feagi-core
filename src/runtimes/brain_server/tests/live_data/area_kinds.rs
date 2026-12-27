//! Sensors other than percentages: every voxel comes with a strength, and the neuron decides if that is enough

use super::genome::connected_genome;
use super::*;
use crate::feagi_genome::basis::cortical_unit::{Frames, MotorUnit};
use crate::feagi_agent_loop::frames::{AREA_HEADER_BYTES, SENSOR_HEADER_BYTES, VOXEL_BYTES};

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
            (header.burst, header.sensor_note.used(), fired)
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
        of(SensorUnit::MidiInput),
        of(SensorUnit::DigitalGpio).with_frames(Frames::Incremental),
        motor(MotorUnit::MiscOutput).with_frames(Frames::Incremental),
        motor(MotorUnit::SimpleVisionOutput).with_frames(Frames::Incremental),
        motor(MotorUnit::TextOutput),
        motor(MotorUnit::MidiOutput),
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

#[test]
fn sensors_of_changes_give_each_change_once() {
    let unit = |unit| CorticalUnitSpawnRequest::new(unit).with_channel_size(0, [1, 1, 20]).expect("an area");
    let encoder = |group| unit(Unit::Sensor(SensorUnit::ServoEncoder)).with_group(group);
    // Two channels, with a sign
    let force = unit(Unit::Sensor(SensorUnit::Force)).with_channels(2.try_into().unwrap()).with_frames(Frames::Incremental);
    let sensors = [encoder(0), encoder(1).with_frames(Frames::Incremental), force];
    let size = |unit: &CorticalUnitSpawnRequest| unit.check().expect("a unit").areas(0).next().expect("an area").size();
    let size_of = |unit: &CorticalUnitSpawnRequest| {
        let [x, y, z] = size(unit);
        [x * u32::from(unit.channels().get()), y, z]
    };
    let mut units = sensors.to_vec();
    units.extend(sensors.iter().enumerate().map(|(group, sensor)| {
        let motor = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::MiscOutput)).with_group(group as u16);
        motor.with_channel_size(0, size_of(sensor)).expect("an area")
    }));

    let zenoh = free_address();
    let brain = start_brain_with_genome(zenoh, free_address(), connected_genome(BURSTS_PER_SECOND, &units, &[(0, 3), (1, 4), (2, 5)]));
    let found = connection(zenoh, "matched", &units).expect("accepted");
    assert!(found.registration().created.is_empty(), "the areas of the brain are used");
    found.close();

    // One program sends the sensors, another reads what fires behind them
    let watch = connection(zenoh, "watch", &units[3..]).expect("accepted");
    let mut agent = FeagiAgent::new(network(zenoh), id("changes"), &sensors, SafeStop::LeftToController).unwrap();
    next_burst(&mut agent);
    // The places that fired behind a sensor, once for each burst in which some did
    let once = |agent: &mut FeagiAgent, sensor: usize, channel: u16, value: f32| {
        while watch.read_next(|_, _| ()).expect("connected").is_some() {}
        agent.set_sensor(sensor, 0, channel, &[value]).unwrap();
        agent.send();
        let mut seen: Vec<Vec<u32>> = Vec::new();
        let (mut bursts, start) = (0, Instant::now());
        while bursts < 10 {
            let frame = watch.read_next(|_, areas| {
                let of_sensor = areas.filter(|area| usize::from(area.number) == sensor);
                of_sensor.flat_map(|area| area.voxels().map(|(place, _)| place)).collect::<Vec<_>>()
            });
            match frame.expect("connected") {
                Some(places) => {
                    bursts += 1;
                    seen.extend((!places.is_empty()).then_some(places));
                }
                None => std::thread::sleep(Duration::from_millis(1)),
            }
            assert!(start.elapsed() < LIMIT, "no bursts");
        }
        seen
    };

    // The absolute one is held for a burst, the change is not
    let absolute = once(&mut agent, 0, 0, 0.25);
    assert_eq!(absolute.len(), 2, "{absolute:?}");
    let change = once(&mut agent, 1, 0, 0.25);
    assert_eq!(change, absolute[..1], "the same neurons, once");

    let up = once(&mut agent, 2, 0, 0.5);
    let down = once(&mut agent, 2, 0, -0.5);
    assert_eq!((up.len(), down.len()), (1, 1), "{up:?} {down:?}");
    assert_ne!(up, down);
    // The change of the first channel doesn't go again with that of the second
    let second = once(&mut agent, 2, 1, -0.5);
    assert_eq!(second.len(), 1, "{second:?}");
    assert!(second[0].iter().all(|place| !down[0].contains(place)), "{down:?} {second:?}");
    // Two changes sent within one burst both reach the brain
    for _ in 0..10 {
        while watch.read_next(|_, _| ()).expect("connected").is_some() {}
        for value in [0.5, -0.5] {
            agent.set_sensor(2, 0, 0, &[value]).unwrap();
            agent.send();
        }
        let (mut places, mut bursts, start) = (Vec::new(), 0, Instant::now());
        while bursts < 10 {
            let frame = watch.read_next(|_, areas| {
                let of_sensor = areas.filter(|area| usize::from(area.number) == 2);
                of_sensor.flat_map(|area| area.voxels().map(|(place, _)| place)).collect::<Vec<_>>()
            });
            match frame.expect("connected") {
                Some(fired) => {
                    bursts += 1;
                    places.extend(fired);
                }
                None => std::thread::sleep(Duration::from_millis(1)),
            }
            assert!(start.elapsed() < LIMIT, "no bursts");
        }
        assert!(up[0].iter().chain(&down[0]).all(|place| places.contains(place)), "{up:?} {down:?} {places:?}");
    }
    watch.close();
    agent.disconnect();
    stop_brain(brain);
}
