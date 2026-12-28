//! The layout of the frames, and that no frame a node could send does any harm

#![cfg(feature = "alloc")]

use core::num::{NonZeroU16, NonZeroU32, NonZeroU8};
use crate::basis::feagi_id::feagi_id::FeagiID;
use crate::feagi_interop::node::agent_uuid::AgentUuidBytes;
use crate::feagi_interop::node::feagi_node_id::FeagiNodeID;
use crate::feagi_io_units::{CorticalUnitSpawnRequest, MotorUnit, PoseSchema, SensorUnit, Unit};
use crate::feagi_agent_loop::description::Description;
use crate::feagi_agent_loop::frames::*;
use crate::feagi_agent_loop::keys::{agent_of_sensor_key, all_sensors_key, motor_key, registration_key, sensor_key, state_key};
use crate::feagi_agent_loop::registration::*;
use crate::feagi_agent_loop::registry::{AgentArea, AgentRegistry, AreaDirection, ReceiveError, RegisterError, MAX_AGENTS};

const SESSION: u32 = 0x0403_0201;

fn node(number: u8) -> FeagiNodeID {
    FeagiNodeID::from_id_bytes([number; 8])
}

/// Nobody is away
fn here(_: FeagiNodeID) -> bool {
    false
}

fn id(name: &str) -> FeagiAgentIdentifier {
    FeagiAgentIdentifier::try_new(name).unwrap()
}

/// Of the request with every number as long as it gets, without its description
const LARGEST_REQUEST_BYTES: usize = 1311;

/// Area 0 is a sensor of 2x3x4 voxels, area 1 a motor, area 2 a sensor of one voxel
fn registry() -> AgentRegistry<()> {
    let mut registry = AgentRegistry::default();
    let area = |direction, size| AgentArea { direction, size, link: () };
    let areas = vec![
        area(AreaDirection::Sensor, [2, 3, 4]),
        area(AreaDirection::Motor, [1, 1, 10]),
        area(AreaDirection::Sensor, [1, 1, 1]),
    ];
    registry.register(test_uuid("one"), Some(id("one")), node(1), NonZeroU32::new(SESSION).unwrap(), areas, here).unwrap();
    registry
}

/// The brain's time in these tests
const NOW: u32 = 10_000;

fn sensor_frame(session: u32, sequence: u32, areas: &[(u16, &[(u32, f32)])]) -> Vec<u8> {
    let mut buffer = [0; 1024];
    let mut writer = FrameWriter::new_sensor(&mut buffer, SensorHeader { session, sequence, echo_ms: NOW }).unwrap();
    for (number, voxels) in areas {
        writer.start_area(*number).unwrap();
        for (place, strength) in *voxels {
            writer.write_voxel(*place, *strength).unwrap();
        }
    }
    writer.finish().to_vec()
}

fn receive(registry: &mut AgentRegistry<()>, bytes: &[u8]) -> Result<u32, FrameError> {
    match registry.receive(node(1), NOW, 0, bytes, |_, _, _| {}) {
        Ok((session, header)) => {
            assert_eq!(session.get(), SESSION);
            Ok(header.sequence)
        }
        Err(ReceiveError::Refused(error)) => Err(error),
        Err(ReceiveError::NotRegistered) => panic!("the agent is registered"),
    }
}

#[test]
fn the_bytes_of_a_frame_are_as_documented() {
    #[rustfmt::skip]
    assert_eq!(sensor_frame(SESSION, 0x0807_0605, &[(0x0102, &[(0x0D0C_0B0A, 1.0)])]), [
        0xA1, 4, 1, 0,  1, 2, 3, 4,  5, 6, 7, 8,  0x10, 0x27, 0, 0,
        2, 1, 0, 0,  1, 0, 0, 0,
        0x0A, 0x0B, 0x0C, 0x0D,  0, 0, 0x80, 0x3F,
    ]);

    let header = BrainHeader {
        state: BrainState::Paused,
        session: 1,
        burst: 2,
        sensor_note: SensorNote::Used(3),
        refused: Some((4, FrameError::AreaTwice)),
        has_motor_values: true,
        time_ms: 0x0102_0304,
        microseconds_between_bursts: 5,
    };
    let mut buffer = [0xFF; BRAIN_HEADER_BYTES];
    let frame = FrameWriter::new_brain(&mut buffer, header).unwrap().finish();
    #[rustfmt::skip]
    assert_eq!(frame, [
        0xB1, 4, 1, 8,  1, 0, 0, 0,  2, 0, 0, 0,  3, 0, 0, 0,  4, 0, 0, 0,  5, 0, 0, 0,  0, 0, 7, 0,
        4, 3, 2, 1,
    ]);
    let (read, areas) = read_brain_frame(frame).unwrap();
    assert_eq!(read, header);
    assert_eq!(areas.count(), 0);
}

#[test]
fn a_valid_frame_gives_its_voxels() {
    let mut registry = registry();
    let voxels = [(0, 0.5), (23, 1.0)];
    let mut got = Vec::new();
    let frame = sensor_frame(SESSION, 1, &[(2, &[]), (0, &voxels)]);
    registry
        .receive(node(1), NOW, 0, &frame, |area, frame, _| got.push((area.size, frame.voxels().collect::<Vec<_>>())))
        .unwrap();
    assert_eq!(got, [([1, 1, 1], vec![]), ([2, 3, 4], voxels.to_vec())]);
}

#[test]
fn places_go_through_x_then_y_then_z() {
    let size = [2, 3, 4];
    let mut place = 0;
    for z in 0..4 {
        for y in 0..3 {
            for x in 0..2 {
                assert_eq!(place_of([x, y, z], size), Some(place));
                assert_eq!(voxel_at(place, size), Some([x, y, z]));
                place += 1;
            }
        }
    }
    assert_eq!(voxel_at(place, size), None);
    assert_eq!(voxel_at(0, [0, 1, 1]), None);
    assert_eq!(place_of([2, 0, 0], size), None);
    assert_eq!(place_of([u32::MAX - 1, 1, 0], [u32::MAX, 2, 1]), None, "does not fit 32 bits");
}

#[test]
fn every_wrong_frame_is_refused_for_the_right_reason() {
    let one: &[(u32, f32)] = &[(0, 1.0)];
    let change = |at: usize, to: u8| {
        let mut frame = sensor_frame(SESSION, 1, &[(0, one)]);
        frame[at] = to;
        frame
    };
    let mut longer = sensor_frame(SESSION, 1, &[(0, one)]);
    longer.push(0);
    let cases = [
        (vec![], FrameError::TooShort),
        (longer, FrameError::TooLong),
        (vec![0; 10_000], FrameError::TooLong),
        (change(0, 0xB1), FrameError::WrongKind),
        (change(1, FRAME_VERSION + 1), FrameError::WrongVersion),
        (sensor_frame(SESSION + 1, 1, &[(0, one)]), FrameError::WrongSession),
        (sensor_frame(SESSION, 0, &[(0, one)]), FrameError::OldSequence),
        (sensor_frame(SESSION, 1, &[(3, one)]), FrameError::UnknownArea),
        (sensor_frame(SESSION, 1, &[(200, one)]), FrameError::UnknownArea),
        (sensor_frame(SESSION, 1, &[(0, one), (0, one)]), FrameError::AreaTwice),
        (change(18, 1), FrameError::UnknownEncoding),
        (sensor_frame(SESSION, 1, &[(0, &[(24, 1.0)])]), FrameError::VoxelOutside),
        (sensor_frame(SESSION, 1, &[(0, &[(0, f32::NAN)])]), FrameError::BadStrength),
        (sensor_frame(SESSION, 1, &[(0, &[(0, f32::INFINITY)])]), FrameError::BadStrength),
        (sensor_frame(SESSION, 1, &[(1, one)]), FrameError::WrongDirection),
        // Says it has more voxels or areas than it does
        (change(20, 2), FrameError::TooShort),
        (change(23, 0xFF), FrameError::TooShort),
        (change(2, 2), FrameError::TooShort),
        (change(2, 0), FrameError::TooLong),
    ];
    for (number, (frame, expected)) in cases.into_iter().enumerate() {
        let mut registry = registry();
        let mut is_used = false;
        let result = registry.receive(node(1), NOW, 0, &frame, |_, _, _| is_used = true);
        assert_eq!(result, Err(ReceiveError::Refused(expected)), "case {number}");
        assert!(!is_used, "case {number}: nothing of a refused frame is used");
        let agent = registry.agents_mut().next().unwrap();
        assert_eq!(agent.take_refused(NOW).map(|(_, error)| error), Some(expected));
        assert_eq!(agent.take_refused(NOW), None);
        assert_eq!(
            receive(&mut registry, &sensor_frame(SESSION, 1, &[(0, one)])),
            Ok(1),
            "case {number}: the next right frame is used"
        );
    }
}

/// The good area comes first, and still must not be used
#[test]
fn one_wrong_area_refuses_the_whole_frame() {
    let mut registry = registry();
    let frame = sensor_frame(SESSION, 1, &[(0, &[(0, 1.0)]), (2, &[(1, 1.0)])]);
    let result = registry.receive(node(1), NOW, 0, &frame, |_, _, _| panic!("nothing of it may be used"));
    assert_eq!(result, Err(ReceiveError::Refused(FrameError::VoxelOutside)));
}

#[test]
fn frames_count_up_and_around() {
    let mut registry = registry();
    let mut send = |sequence| receive(&mut registry, &sensor_frame(SESSION, sequence, &[]));
    assert_eq!(send(5), Ok(5));
    assert_eq!(send(5), Err(FrameError::OldSequence));
    assert_eq!(send(4), Err(FrameError::OldSequence));
    assert_eq!(send(0x7000_0000), Ok(0x7000_0000));
    assert_eq!(send(0xE000_0000), Ok(0xE000_0000));
    assert_eq!(send(u32::MAX), Ok(u32::MAX));
    assert_eq!(send(1), Ok(1));
    assert_eq!(send(u32::MAX), Err(FrameError::OldSequence));
}

#[test]
fn cut_off_frames_are_refused_at_every_length() {
    let frame = sensor_frame(SESSION, 1, &[(0, &[(0, 1.0), (5, 1.0)]), (2, &[(0, 1.0)])]);
    for length in 0..frame.len() {
        assert_eq!(receive(&mut registry(), &frame[..length]), Err(FrameError::TooShort), "length {length}");
        assert!(read_brain_frame(&frame[..length]).is_err());
    }
    assert_eq!(receive(&mut registry(), &frame), Ok(1));
}

//region Shorter encodings

/// A sensor frame with area 0 of the test registry, 2x3x4, written from these places and values
fn byte_frame(values: &[(u32, u8)]) -> Vec<u8> {
    let mut buffer = [0; 1024];
    let mut writer = FrameWriter::new_sensor(&mut buffer, SensorHeader { session: SESSION, sequence: 1, echo_ms: NOW }).unwrap();
    let value_at = |voxel| {
        let place = place_of(voxel, [2, 3, 4]).unwrap();
        values.iter().find(|(of, _)| *of == place).and_then(|(_, value)| NonZeroU8::new(*value))
    };
    writer.byte_area(0, [2, 3, 4], value_at).unwrap();
    writer.finish().to_vec()
}

/// A frame of one area with this encoding, count and payload
fn frame_of_area(encoding: u8, count: u32, payload: &[u8]) -> Vec<u8> {
    let mut frame = sensor_frame(SESSION, 1, &[]);
    frame[2] = 1;
    frame.extend([0, 0, encoding, 0]);
    frame.extend(count.to_le_bytes());
    frame.extend(payload);
    frame
}

fn voxels_of(frame: &[u8]) -> Vec<(u32, f32)> {
    let (_, mut areas) = read_sensor_frame(frame).unwrap();
    areas.next().unwrap().voxels().collect()
}

#[test]
fn the_bytes_of_the_shorter_encodings_are_as_documented() {
    // 24 voxels: 2 values are shortest as bits
    #[rustfmt::skip]
    assert_eq!(byte_frame(&[(1, 7), (23, 255)])[16..], [
        0, 0, 3, 0,  2, 0, 0, 0,  24, 0, 0, 0,  0b10, 0, 0x80, 0,  7, 255, 0, 0,
    ]);
    let values: Vec<(u32, u8)> = (0..23).map(|place| (place, place as u8 + 1)).collect();
    let frame = byte_frame(&values);
    assert_eq!(frame[16..24], [0, 0, 2, 0, 24, 0, 0, 0]);
    assert_eq!(frame[24..], (1..=23).chain([0]).collect::<Vec<u8>>());
}

#[test]
fn the_shortest_encoding_is_written_and_gives_the_values() {
    for count in 0..=24 {
        let values: Vec<(u32, u8)> = (0..count).map(|place| (place, 200)).collect();
        let frame = byte_frame(&values);
        let listed = 8 * count as usize;
        let bits = 4 + 4 + (count as usize).next_multiple_of(4);
        assert_eq!(frame.len(), 16 + 8 + listed.min(24).min(bits), "{count} values");
        let expected: Vec<(u32, f32)> = (0..count).map(|place| (place, 200.0)).collect();
        assert_eq!(voxels_of(&frame), expected, "{count} values");
        assert_eq!(receive(&mut registry(), &frame), Ok(1));
    }
}

#[test]
fn a_voxel_of_value_0_is_none() {
    assert_eq!(voxels_of(&frame_of_area(2, 8, &[0; 8])), []);
    assert_eq!(voxels_of(&frame_of_area(2, 4, &[0, 1, 2, 0])), [(1, 1.0), (2, 2.0)]);
    // A set bit with value 0
    assert_eq!(voxels_of(&frame_of_area(3, 2, &[24, 0, 0, 0, 0b11, 0, 0, 0, 0, 9, 0, 0])), [(1, 9.0)]);
}

#[test]
fn an_area_of_one_voxel_never_goes_as_bits() {
    let mut buffer = [0; 64];
    let mut writer = FrameWriter::new_sensor(&mut buffer, SensorHeader { session: SESSION, sequence: 1, echo_ms: NOW }).unwrap();
    writer.byte_area(2, [1, 1, 1], |_| NonZeroU8::new(5)).unwrap();
    let frame = writer.finish().to_vec();
    assert_eq!(frame[16..], [2, 0, 2, 0, 1, 0, 0, 0, 5, 0, 0, 0]);
    assert_eq!(receive(&mut registry(), &frame), Ok(1));
}

#[test]
fn wrong_shorter_areas_are_refused() {
    let refused = |frame: &[u8]| receive(&mut registry(), frame).unwrap_err();
    // Another number of voxels than the area has
    assert_eq!(refused(&frame_of_area(2, 20, &[1; 20])), FrameError::VoxelOutside);
    assert_eq!(refused(&frame_of_area(3, 0, &[25, 0, 0, 0, 0, 0, 0, 0])), FrameError::VoxelOutside);
    // A value without its bit
    assert_eq!(refused(&frame_of_area(3, 1, &[24, 0, 0, 0, 0, 0, 0, 0, 9, 0, 0, 0])), FrameError::TooShort);
    // A bit after the last voxel
    assert_eq!(refused(&frame_of_area(3, 1, &[20, 0, 0, 0, 0, 0, 0x10, 0, 9, 0, 0, 0])), FrameError::VoxelOutside);
    // Set bits and values don't match
    assert_eq!(refused(&frame_of_area(3, 2, &[24, 0, 0, 0, 1, 0, 0, 0, 9, 9, 0, 0])), FrameError::TooShort);
    // Cut off, too long, and counts no frame can hold
    let frame = byte_frame(&[(1, 7), (23, 255)]);
    for length in 16..frame.len() {
        assert_eq!(refused(&frame[..length]), FrameError::TooShort, "length {length}");
    }
    assert_eq!(refused(&[frame.clone(), vec![0; 4]].concat()), FrameError::TooLong);
    for (encoding, payload) in [(0, [0; 8]), (2, [0; 8]), (3, [24, 0, 0, 0, 0, 0, 0, 0]), (3, [0xFF; 8])] {
        assert_eq!(refused(&frame_of_area(encoding, u32::MAX, &payload)), FrameError::TooShort, "encoding {encoding}");
    }
    assert_eq!(refused(&frame_of_area(1, 0, &[])), FrameError::UnknownEncoding);
}

/// A late frame of an earlier registration may hold another size. The session is what is said
#[test]
fn an_earlier_session_is_said_before_the_size() {
    let mut frame = frame_of_area(2, 20, &[1; 20]);
    frame[4] ^= 1;
    assert_eq!(receive(&mut registry(), &frame), Err(FrameError::WrongSession));
}

#[test]
fn a_brain_frame_has_no_shorter_encoding() {
    let header = BrainHeader {
        state: BrainState::Running,
        session: 1,
        burst: 2,
        sensor_note: SensorNote::Nothing,
        refused: None,
        microseconds_between_bursts: 5,
        has_motor_values: true,
        time_ms: 0,
    };
    for (encoding, payload) in [(2, &[1, 0, 0, 0][..]), (3, &[1, 0, 0, 0, 1, 0, 0, 0, 9, 0, 0, 0][..])] {
        let mut buffer = [0; BRAIN_HEADER_BYTES];
        let mut frame = FrameWriter::new_brain(&mut buffer, header).unwrap().finish().to_vec();
        frame[24] = 1;
        frame.extend([0, 0, encoding, 1, 1, 0, 0, 0]);
        frame.extend(payload);
        assert_eq!(read_brain_frame(&frame).err(), Some(FrameError::UnknownEncoding), "encoding {encoding}");
    }
}

#[test]
fn an_area_that_does_not_fit_leaves_the_areas_before_it() {
    let mut buffer = [0; 16 + 16 + 8 + 4];
    let header = SensorHeader { session: SESSION, sequence: 1, echo_ms: NOW };
    let mut writer = FrameWriter::new_sensor(&mut buffer, header).unwrap();
    writer.start_area(2).unwrap();
    writer.write_voxel(0, 1.0).unwrap();
    assert_eq!(writer.byte_area(0, [2, 3, 4], |_| NonZeroU8::new(9)), Err(BufferFull));
    let frame = writer.finish().to_vec();
    assert_eq!(frame, sensor_frame(SESSION, 1, &[(2, &[(0, 1.0)])]));
}

/// The values change after they were counted, from none to all and back
#[test]
fn a_picture_that_changes_while_written_gives_a_right_frame_or_none() {
    for (before, after) in [(0, 24), (24, 0), (2, 24), (8, 0), (23, 1), (1, 23)] {
        for room in 16..=16 + 8 + 24 * 8 {
            let mut buffer = vec![0xEE; room];
            let header = SensorHeader { session: SESSION, sequence: 1, echo_ms: NOW };
            let mut writer = FrameWriter::new_sensor(&mut buffer, header).unwrap();
            let mut asked = 0;
            let written = writer.byte_area(0, [2, 3, 4], |voxel| {
                asked += 1;
                let count = if asked <= 24 { before } else { after };
                NonZeroU8::new(u8::from(place_of(voxel, [2, 3, 4]).unwrap() < count) * 9)
            });
            let frame = writer.finish().to_vec();
            let expected = match written {
                Ok(()) => (0..after).map(|place| (place, 9.0)).collect::<Vec<_>>(),
                Err(BufferFull) => {
                    // A buffer for the listed encoding is always enough
                    assert!(room < 16 + 8 + 24 * 8);
                    assert_eq!(frame.len(), 16, "nothing of the area stays");
                    continue;
                }
            };
            assert_eq!(voxels_of(&frame), expected, "{before} then {after}, {room} bytes");
        }
    }
}

//endregion

/// Half of them random from start to end, half a valid frame with some bytes changed
#[test]
fn random_frames_do_no_harm() {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut random = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let listed = sensor_frame(SESSION, 1, &[(0, &[(0, 1.0), (5, 1.0)]), (2, &[(0, 1.0)])]);
    let as_bits = byte_frame(&[(1, 7), (23, 255)]);
    let as_bytes = byte_frame(&(0..20).map(|place| (place, 9)).collect::<Vec<_>>());
    let mut refused = 0;
    for round in 0..60_000 {
        let valid = [&listed, &as_bits, &as_bytes][round / 2 % 3];
        let bytes: Vec<u8> = if round % 2 == 0 {
            (0..random() % 200).map(|_| random() as u8).collect()
        } else {
            let mut bytes = valid.clone();
            for _ in 0..=random() % 3 {
                let at = random() as usize % bytes.len();
                bytes[at] = random() as u8;
            }
            bytes
        };
        let _ = read_brain_frame(&bytes);
        if let Ok((request, rest)) = AgentRegistrationRequest::read(&bytes) {
            let _ = Description::read(rest, bytes.len() - rest.len(), &request.units);
        }
        let mut registry = registry();
        let result = registry.receive(node(1), NOW, 0, &bytes, |area, frame, _| {
            let voxels = area.size.iter().product::<u32>();
            assert!(frame.voxels().all(|(place, strength)| place < voxels && strength.is_finite()));
        });
        refused += u32::from(result.is_err());
    }
    assert!(refused > 45_000, "only {refused} were refused");
}

#[test]
fn error_codes_survive_the_way() {
    for code in 1..=13 {
        assert_eq!(FrameError::from_code(code).code(), code);
    }
    assert_eq!(FrameError::from_code(0), FrameError::Unknown);
    assert_eq!(FrameError::from_code(99), FrameError::Unknown);
}

#[test]
fn a_buffer_that_is_too_short_is_an_error() {
    let mut buffer = [0; 28];
    assert!(FrameWriter::new_sensor(&mut buffer[..15], SensorHeader { session: 1, sequence: 1, echo_ms: NOW }).is_err());
    let mut writer = FrameWriter::new_sensor(&mut buffer, SensorHeader { session: 1, sequence: 1, echo_ms: NOW }).unwrap();
    writer.start_area(0).unwrap();
    assert_eq!(writer.write_voxel(0, 1.0), Err(BufferFull));
    assert_eq!(writer.finish().len(), 24, "what fits stays valid");
}

//region Registry

#[test]
fn the_same_uuid_on_the_same_node_replaces_the_older_agent() {
    let mut registry = registry();
    let new_session = NonZeroU32::new(99).unwrap();
    // Also under another name
    let replaced = registry.register(test_uuid("one"), Some(id("renamed")), node(1), new_session, vec![], here).unwrap();
    assert_eq!(replaced.iter().map(|agent| agent.session().get()).collect::<Vec<_>>(), [SESSION]);
    assert_eq!(registry.agents().len(), 1);
    assert_eq!(registry
        .receive(node(1), NOW, 0, &sensor_frame(99, 1, &[]), |_, _, _| {})
        .map(|(session, header)| (session, header.sequence)), Ok((new_session, 1)));
}

#[test]
fn a_name_replaces_nobody() {
    let mut registry = registry();
    let replaced = registry.register(test_uuid("two"), Some(id("one")), node(2), NonZeroU32::MIN, vec![], here).unwrap();
    assert!(replaced.is_empty());
    assert_eq!(registry.agents().len(), 2);
}

#[test]
fn the_same_uuid_from_another_node_is_refused_while_the_first_is_connected() {
    let mut registry = registry();
    let session = NonZeroU32::new(99).unwrap();
    // Whatever it asks for, and under whatever name
    for areas in [vec![], vec![AgentArea { direction: AreaDirection::Motor, size: [1, 1, 1], link: () }]] {
        let refused = registry.register(test_uuid("one"), None, node(2), session, areas, here).err();
        assert_eq!(refused, Some(RegisterError::AgentElsewhere));
    }
    assert!(registry.is_elsewhere(test_uuid("one"), node(2), here));
    assert!(!registry.is_elsewhere(test_uuid("one"), node(1), here));
    assert_eq!(receive(&mut registry, &sensor_frame(SESSION, 1, &[])), Ok(1));
    // Away is not connected
    let replaced = registry.register(test_uuid("one"), None, node(2), session, vec![], |away| away == node(1)).unwrap();
    assert_eq!(replaced.iter().map(|agent| agent.node_id()).collect::<Vec<_>>(), [node(1)]);
    assert_eq!(registry.agents().len(), 1);
    assert_eq!(
        registry.receive(node(1), NOW, 0, &sensor_frame(SESSION, 2, &[]), |_, _, _| {}),
        Err(ReceiveError::NotRegistered)
    );
    assert_eq!(
        registry.receive(node(2), NOW, 0, &sensor_frame(SESSION, 2, &[]), |_, _, _| {}),
        Err(ReceiveError::Refused(FrameError::WrongSession))
    );
}

#[test]
fn the_number_of_agents_is_limited_but_known_ones_can_come_back() {
    let mut registry = AgentRegistry::<()>::default();
    let session = NonZeroU32::MIN;
    for number in 0..MAX_AGENTS {
        registry.register(test_uuid(&number.to_string()), None, node(number as u8), session, vec![], here).unwrap();
    }
    let more = registry.register(test_uuid("one more"), None, node(200), session, vec![], here);
    assert_eq!(more.err(), Some(RegisterError::TooManyAgents));
    let back = registry.register(test_uuid("7"), None, node(201), session, vec![], |away| away == node(7));
    assert_eq!(back.unwrap().len(), 1);
    assert_eq!(registry.agents().len(), MAX_AGENTS);
    assert!(registry.remove_node(node(201)).is_some());
    assert!(registry.remove_node(node(201)).is_none());
}

//endregion

//region Registration

fn units(units: &[CorticalUnitSpawnRequest]) -> heapless::Vec<CorticalUnitSpawnRequest, MAX_UNITS_OF_AGENT> {
    heapless::Vec::from_slice(units).unwrap()
}

#[test]
fn the_largest_registration_fits_and_is_read_back() {
    // Every number as long as it gets
    let mut largest = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::RawImu))
        .with_group(u16::MAX)
        .with_hold_last_frame(true);
    for area in 0..3 {
        largest = largest.with_channel_size(area, [6, 1, 1024]).unwrap();
    }
    let stimulated = heapless::Vec::from_slice(&[[u8::MAX; 8]; MAX_STIMULATED_AREAS_OF_AGENT]).unwrap();
    let request = AgentRegistrationRequest::new(AgentUuidBytes::try_from_id_bytes([u8::MAX; 16]).unwrap(), id(&"\u{1F980}".repeat(FeagiAgentIdentifier::MAX_LENGTH)), node(255), units(&vec![largest; MAX_UNITS_OF_AGENT]), stimulated);
    let mut buffer = [0; MAX_REGISTRATION_BYTES];
    let bytes = request.write(&mut buffer).unwrap();
    let (read, rest) = AgentRegistrationRequest::read(bytes).unwrap();
    assert!(rest.is_empty());
    assert_eq!(bytes.len(), LARGEST_REQUEST_BYTES);
    assert_eq!(read.agent_uuid, request.agent_uuid);
    assert_eq!(read.units, request.units);
    assert_eq!(read.stimulated_areas, request.stimulated_areas);
    assert_eq!(read.agent_id, request.agent_id);
    for length in 0..bytes.len() {
        assert_eq!(
            AgentRegistrationRequest::read(&bytes[..length]).err(),
            Some(RegistrationRefusal::Unreadable),
            "length {length}"
        );
    }

    let area = RegisteredArea {
        unit: 31,
        area: 8,
        size: [u32::MAX; 3],
    };
    let accepted = AcceptedRegistration {
        units_apart: Default::default(),
        changed_sensors: Default::default(),
        session: NonZeroU32::MAX,
        areas: heapless::Vec::from_slice(&[area; MAX_AREAS_OF_AGENT]).unwrap(),
        stimulated_areas: heapless::Vec::from_slice(&[[u32::MAX; 3]; MAX_STIMULATED_AREAS_OF_AGENT]).unwrap(),
        has_death_signal: true,
        time_ms: u32::MAX,
        groups: heapless::Vec::from_slice(&[u16::MAX; MAX_UNITS_OF_AGENT]).unwrap(),
        changed_motors: (0..MAX_UNITS_OF_AGENT as u8).fold(UnitSet::default(), |mut units, unit| {
            units.insert(unit);
            units
        }),
        skipped_kinds: u32::MAX,
        deleted_units: u8::MAX,
    };
    let first = MAX_AREAS_OF_AGENT as u16;
    assert_eq!(accepted.number_of_stimulated_area(0), Some(first));
    assert_eq!(accepted.number_of_stimulated_area(MAX_STIMULATED_AREAS_OF_AGENT), None);
    let reply = AgentRegistrationReply::Accepted(accepted);
    let bytes = postcard::to_slice(&reply, &mut buffer).unwrap();
    assert_eq!(postcard::from_bytes::<AgentRegistrationReply>(bytes).unwrap(), reply);

    let conflict = SizeConflict {
        unit: 31,
        area: 8,
        cortical_id: [u8::MAX; 8],
        asked: [u32::MAX; 3],
        found: [u32::MAX; 3],
    };
    let conflicts = SizeConflicts(heapless::Vec::from_slice(&[conflict; MAX_AREAS_OF_AGENT]).unwrap());
    let reply = AgentRegistrationReply::Refused(RegistrationRefusal::SizeDiffers(conflicts));
    let bytes = postcard::to_slice(&reply, &mut buffer).unwrap();
    assert_eq!(postcard::from_bytes::<AgentRegistrationReply>(bytes).unwrap(), reply);
}

#[test]
fn a_request_has_the_uuid_right_after_the_version_and_zeros_are_refused_as_such() {
    let proximity = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Proximity));
    let request = AgentRegistrationRequest::new(test_uuid("one"), None, node(1), units(&[proximity]), StimulatedAreas::new());
    let mut buffer = [0; MAX_REGISTRATION_BYTES];
    let length = request.write(&mut buffer).unwrap().len();
    assert_eq!(buffer[0], 7);
    assert_eq!(&buffer[1..17], test_uuid("one").get_id_bytes());
    buffer[1..17].fill(0);
    assert_eq!(AgentRegistrationRequest::read(&buffer[..length]).err(), Some(RegistrationRefusal::NoAgentUuid));
}

#[test]
fn a_set_of_units_holds_every_place() {
    let mut units = UnitSet::default();
    assert!(units.is_empty());
    for unit in [31, 0, 5, 32, u8::MAX] {
        units.insert(unit);
    }
    assert_eq!(units.iter().collect::<Vec<_>>(), [0, 5, 31]);
    assert!(units.contains(31) && !units.contains(1) && !units.contains(32));
}

#[test]
fn a_stimulated_area_is_written_like_a_sensor_and_counts_in_the_longest_frame() {
    let mut registry = AgentRegistry::default();
    let area = |direction| AgentArea {
        direction,
        size: [1, 1, 1],
        link: (),
    };
    let areas = vec![area(AreaDirection::Motor), area(AreaDirection::Stimulated)];
    registry.register(test_uuid("one"), Some(id("one")), node(1), NonZeroU32::new(SESSION).unwrap(), areas, here).unwrap();
    assert_eq!(receive(&mut registry, &sensor_frame(SESSION, 1, &[(1, &[(0, 0.5)])])), Ok(1));
    assert_eq!(
        receive(&mut registry, &sensor_frame(SESSION, 2, &[(1, &[(1, 0.5)])])),
        Err(FrameError::VoxelOutside)
    );
    // Longer than all that can be written into the stimulated area
    assert_eq!(
        receive(&mut registry, &sensor_frame(SESSION, 3, &[(1, &[(0, 0.5), (0, 0.5)])])),
        Err(FrameError::TooLong)
    );
}

#[test]
fn requests_no_brain_could_accept_are_refused() {
    let read = |request: AgentRegistrationRequest| {
        let mut buffer = [0; MAX_REGISTRATION_BYTES];
        AgentRegistrationRequest::read(request.write(&mut buffer).unwrap()).err()
    };
    let request = |list: &[CorticalUnitSpawnRequest]| AgentRegistrationRequest::new(test_uuid("one"), id("one"), node(1), units(list), StimulatedAreas::new());
    let proximity = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::Proximity));
    let servo = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PositionalServo));

    assert_eq!(read(request(&[proximity, servo])), None);
    assert_eq!(read(request(&[])), Some(RegistrationRefusal::NoUnits));
    let stimulated_areas = heapless::Vec::from_slice(&[*b"___pain_"]).unwrap();
    assert_eq!(
        read(AgentRegistrationRequest {
            stimulated_areas,
            ..request(&[])
        }),
        None
    );
    assert_eq!(
        read(AgentRegistrationRequest {
            version: 9,
            ..request(&[proximity])
        }),
        Some(RegistrationRefusal::UnknownVersion {
            supported: REGISTRATION_VERSION
        })
    );
    // The version before agents had a UUID
    assert_eq!(
        read(AgentRegistrationRequest {
            version: 6,
            ..request(&[proximity])
        }),
        Some(RegistrationRefusal::UnknownVersion {
            supported: REGISTRATION_VERSION
        })
    );
    let not_a_pose = proximity.with_pose_schema(PoseSchema::Avian);
    assert!(matches!(read(request(&[servo, not_a_pose])), Some(RegistrationRefusal::UnitRefused { unit: 1, .. })));
    let too_deep = proximity.with_channel_size(0, [1, 1, 1025]).unwrap();
    assert!(matches!(read(request(&[servo, too_deep])), Some(RegistrationRefusal::UnitRefused { unit: 1, .. })));
    let many_channels = proximity.with_channels(NonZeroU16::MAX).with_channel_size(0, [1, 1, 1024]).unwrap();
    assert_eq!(read(request(&[many_channels])), Some(RegistrationRefusal::TooManyVoxels));
    assert_eq!(AgentRegistrationRequest::read(&[]).err(), Some(RegistrationRefusal::Unreadable));
    assert_eq!(
        AgentRegistrationRequest::read(&[REGISTRATION_VERSION; 100_000]).err(),
        Some(RegistrationRefusal::Unreadable)
    );
}

#[test]
fn a_registration_keeps_every_pose_schema() {
    let pose = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PoseEstimation));
    let schemas = [
        PoseSchema::HumanBody,
        PoseSchema::HumanHand,
        PoseSchema::HumanFace,
        PoseSchema::Quadruped,
        PoseSchema::Avian,
        PoseSchema::Arthropod,
        PoseSchema::Object6DoF,
        PoseSchema::Custom,
    ];
    let asked: Vec<_> = schemas
        .into_iter()
        .zip(0..)
        .map(|(schema, group)| pose.with_group(group).with_pose_schema(schema))
        .collect();
    let request = AgentRegistrationRequest::new(test_uuid("one"), id("one"), node(1), units(&asked), StimulatedAreas::new());
    let mut buffer = [0; MAX_REGISTRATION_BYTES];
    let (read, rest) = AgentRegistrationRequest::read(request.write(&mut buffer).unwrap()).unwrap();
    assert!(rest.is_empty());
    assert_eq!(read.units, request.units);
}

#[test]
fn agents_without_a_name_do_not_replace_each_other() {
    let mut registry = AgentRegistry::<()>::default();
    let session = NonZeroU32::new(SESSION).unwrap();
    assert!(registry.register(test_uuid("first"), None, node(1), session, Vec::new(), here).unwrap().is_empty());
    assert!(registry.register(test_uuid("second"), None, node(2), session, Vec::new(), here).unwrap().is_empty());
    assert_eq!(registry.agents().len(), 2);
}

#[test]
fn names_are_checked_when_read_too() {
    assert_eq!(FeagiAgentIdentifier::try_new(""), Err(FeagiAgentIdentifierError::Empty));
    let longest = "\u{e9}".repeat(32);
    assert_eq!(id(&longest).as_str(), longest);
    assert_eq!(
        FeagiAgentIdentifier::try_new(&"a".repeat(33)),
        Err(FeagiAgentIdentifierError::TooLong)
    );
    assert_eq!(FeagiAgentIdentifier::try_new("a/b"), Err(FeagiAgentIdentifierError::InvalidCharacter));
    let mut buffer = [0; 64];
    let written = postcard::to_slice(&*"a".repeat(33), &mut buffer).unwrap();
    assert!(postcard::from_bytes::<FeagiAgentIdentifier>(written).is_err());
    let written = postcard::to_slice("a/b", &mut buffer).unwrap();
    assert!(postcard::from_bytes::<FeagiAgentIdentifier>(written).is_err());
}

//endregion

#[test]
fn the_agent_is_read_back_from_its_key() {
    assert_eq!(agent_of_sensor_key(&sensor_key(node(1), node(2))), Some(node(2)));
    for other in [motor_key(node(1), node(2)), state_key(node(1), node(2)), all_sensors_key(node(1)), registration_key(node(1))] {
        assert_eq!(agent_of_sensor_key(&other), None, "{other}");
    }
    assert_eq!(agent_of_sensor_key("feagi/x/agents/not-an-id/sensors"), None);
    assert_eq!(agent_of_sensor_key(""), None);
}

#[test]
fn old_data_is_refused_until_a_newer_value_comes() {
    let mut registry = registry();
    let frame = |sequence, echo_ms| {
        let mut buffer = [0; 64];
        let header = SensorHeader {
            session: SESSION,
            sequence,
            echo_ms,
        };
        FrameWriter::new_sensor(&mut buffer, header).unwrap().finish().to_vec()
    };
    let take = |registry: &mut AgentRegistry<()>, now| registry.agents_mut().next().unwrap().take_refused(now);
    // The clock wraps around between the echo and the arrival
    let echo = u32::MAX - 100;
    assert!(registry.receive(node(1), echo.wrapping_add(MAX_DATA_AGE_MS), 0, &frame(1, echo), |_, _, _| {}).is_ok());
    let late = echo.wrapping_add(MAX_DATA_AGE_MS + 1);
    let refused = registry.receive(node(1), late, 0, &frame(2, echo), |_, _, _| panic!("nothing of it may be used"));
    assert_eq!(refused, Err(ReceiveError::Refused(FrameError::TooOld)));
    assert_eq!(take(&mut registry, late), Some((2, FrameError::TooOld)));
    // A frame sent before the agent read that doesn't end it
    assert!(registry.receive(node(1), late, 0, &frame(3, late - 1), |_, _, _| {}).is_ok());
    assert_eq!(take(&mut registry, late + 1), Some((2, FrameError::TooOld)));
    assert!(registry.receive(node(1), late + 2, 0, &frame(4, late), |_, _, _| {}).is_ok());
    assert_eq!(take(&mut registry, late + 2), None);
    // A time ahead of the brain's is too old as well
    let ahead = registry.receive(node(1), late, 0, &frame(5, late + 1), |_, _, _| {});
    assert_eq!(ahead, Err(ReceiveError::Refused(FrameError::TooOld)));
}

/// An agent that waits for a frame sends it again to hear whether it arrived. The brain frame must say so, also while it
/// repeats that the same frame was too old when the burst came, or the agent waits for good
#[test]
fn a_copy_of_a_frame_dropped_as_too_old_is_said_to_be_old() {
    let mut registry = registry();
    let session = NonZeroU32::new(SESSION).unwrap();
    let take = |registry: &mut AgentRegistry<()>| registry.agents_mut().next().unwrap().take_refused(NOW);
    let frame = sensor_frame(SESSION, 7, &[]);
    assert_eq!(receive(&mut registry, &frame), Ok(7));
    registry.refuse_old(session, 7);
    assert_eq!(take(&mut registry), Some((7, FrameError::TooOld)));
    for _ in 0..3 {
        assert_eq!(receive(&mut registry, &frame), Err(FrameError::OldSequence));
        assert_eq!(take(&mut registry), Some((7, FrameError::OldSequence)));
        // Said once, and the age again after it
        assert_eq!(take(&mut registry), Some((7, FrameError::TooOld)));
    }
}

#[test]
fn a_brain_frame_says_used_or_received_and_never_both() {
    let mut buffer = [0; BRAIN_HEADER_BYTES];
    let header = BrainHeader {
        state: BrainState::Busy,
        session: SESSION,
        burst: 1,
        sensor_note: SensorNote::Received(u32::MAX),
        refused: None,
        microseconds_between_bursts: 1_000,
        has_motor_values: false,
        time_ms: NOW,
    };
    FrameWriter::new_brain(&mut buffer, header).unwrap().finish();
    let (read, _) = read_brain_frame(&buffer).unwrap();
    assert_eq!(read.sensor_note, SensorNote::Received(u32::MAX));
    assert_eq!(read.sensor_note.used(), None);
    buffer[26] |= 2;
    assert_eq!(read_brain_frame(&buffer).err(), Some(FrameError::WrongKind));
}

#[test]
fn after_a_pause_of_its_own_the_brain_says_what_arrived_until_it_used_or_refused_a_frame() {
    let mut registry = registry();
    let session = NonZeroU32::new(SESSION).unwrap();
    let note = |registry: &AgentRegistry<()>| registry.agents()[0].sensor_note();
    let pause = |registry: &mut AgentRegistry<()>| registry.agents_mut().next().unwrap().paused_by_itself();
    let burst = |registry: &mut AgentRegistry<()>| registry.agents_mut().next().unwrap().burst_ran();
    assert_eq!(receive(&mut registry, &sensor_frame(SESSION, u32::MAX, &[])), Ok(u32::MAX));
    assert_eq!(note(&registry), SensorNote::Nothing);
    pause(&mut registry);
    assert_eq!(note(&registry), SensorNote::Received(u32::MAX));
    // Three bursts after the pause
    for _ in 0..2 {
        burst(&mut registry);
        assert_eq!(note(&registry), SensorNote::Received(u32::MAX));
    }
    burst(&mut registry);
    assert_eq!(note(&registry), SensorNote::Nothing);
    pause(&mut registry);
    registry.mark_used(session, u32::MAX);
    assert_eq!(note(&registry), SensorNote::Used(u32::MAX));
    // A frame dropped as too old after it arrived is never said, also across the end of the numbers
    assert_eq!(receive(&mut registry, &sensor_frame(SESSION, 1, &[])), Ok(1));
    pause(&mut registry);
    registry.refuse_old(session, 1);
    assert_eq!(note(&registry), SensorNote::Used(u32::MAX));
    pause(&mut registry);
    assert_eq!(note(&registry), SensorNote::Used(u32::MAX));
}

/// What a reader that knows nothing of repeats gets, such as the Trainer, is the frame's own burst
#[test]
fn a_brain_frame_gives_only_its_own_burst_unless_asked_for_the_earlier_ones() {
    let header = BrainHeader {
        state: BrainState::Running,
        session: 1,
        burst: 9,
        sensor_note: SensorNote::Nothing,
        refused: None,
        microseconds_between_bursts: 10_000,
        has_motor_values: true,
        time_ms: 0,
    };
    let mut buffer = [0; 256];
    let mut writer = FrameWriter::new_brain(&mut buffer, header).unwrap();
    for (number, age) in [(0, 200), (0, 2), (1, 2), (1, 0)] {
        writer.start_repeated_area(number, age).unwrap();
        writer.write_voxel(u32::from(age), 1.0).unwrap();
    }
    let length = writer.finish().len();
    let (_, areas) = read_brain_frame(&buffer[..length]).unwrap();
    assert_eq!(areas.clone().map(|area| (area.number, area.age)).collect::<Vec<_>>(), [(1, 0)]);
    assert_eq!(areas.ages().collect::<Vec<_>>(), [0]);
    let all = areas.up_to_age(u8::MAX);
    assert_eq!(all.ages().collect::<Vec<_>>(), [200, 2, 0]);
    assert_eq!(all.clone().of_age(2).map(|area| area.number).collect::<Vec<_>>(), [0, 1]);
    assert_eq!(all.up_to_age(199).count(), 3);
}
