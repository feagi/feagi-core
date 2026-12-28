//! The bytes that go into genome files. If one of these changes, old files stop reading right.

use core::num::NonZeroU16;
use crate::feagi_io_units::{
    AreaCoding, CorticalUnitSpawnRequest, Frames, MotorUnit, Placement, PoseSchema, SensorUnit, Unit, UnitArea, UnitAreaRole, ValueCount,
};
use serde::Serialize;

fn bytes<T: Serialize>(value: &T) -> Vec<u8> {
    let mut buffer = [0u8; 64];
    postcard::to_slice(value, &mut buffer).expect("fits").to_vec()
}

#[test]
fn sensor_units_keep_their_numbers() {
    let expected = [
        (SensorUnit::Infrared, 0u8),
        (SensorUnit::Proximity, 1),
        (SensorUnit::Shock, 2),
        (SensorUnit::Battery, 3),
        (SensorUnit::ServoEncoder, 4),
        (SensorUnit::Force, 5),
        (SensorUnit::AnalogGpio, 6),
        (SensorUnit::DigitalGpio, 7),
        (SensorUnit::CountInput, 8),
        (SensorUnit::RawImu, 9),
        (SensorUnit::SmartImu, 10),
        (SensorUnit::CartesianPosition, 11),
        (SensorUnit::SimpleVision, 12),
        (SensorUnit::SegmentedVision, 13),
        (SensorUnit::MiscInput, 14),
        (SensorUnit::TextInput, 15),
        (SensorUnit::DepthMap, 16),
        (SensorUnit::ObjectSegmentationInput, 17),
        (SensorUnit::AudioInput, 18),
        (SensorUnit::MidiInput, 19),
    ];
    assert_eq!(expected.len(), SensorUnit::ALL.len());
    for (unit, number) in expected {
        assert_eq!(bytes(&unit), [number], "{unit:?}");
        assert_eq!(SensorUnit::ALL.get(usize::from(number)), Some(&unit));
    }
}

#[test]
fn motor_units_keep_their_numbers() {
    let expected = [
        (MotorUnit::RotaryMotor, 0u8),
        (MotorUnit::PositionalServo, 1),
        (MotorUnit::Muscle, 2),
        (MotorUnit::Gaze, 3),
        (MotorUnit::CountOutput, 4),
        (MotorUnit::ImageEnhancements, 5),
        (MotorUnit::SpatialPointer, 6),
        (MotorUnit::AngularPointer, 7),
        (MotorUnit::SimpleVisionOutput, 8),
        (MotorUnit::MiscOutput, 9),
        (MotorUnit::TextOutput, 10),
        (MotorUnit::ObjectSegmentationOutput, 11),
        (MotorUnit::PoseEstimation, 12),
        (MotorUnit::AudioOutput, 13),
        (MotorUnit::MidiOutput, 14),
        (MotorUnit::DigitalGpioOutput, 15),
        (MotorUnit::AnalogGpioOutput, 16),
    ];
    assert_eq!(expected.len(), MotorUnit::ALL.len());
    for (unit, number) in expected {
        assert_eq!(bytes(&unit), [number], "{unit:?}");
        assert_eq!(MotorUnit::ALL.get(usize::from(number)), Some(&unit));
    }
    assert_eq!(bytes(&Unit::Sensor(SensorUnit::Force)), [0, 5]);
    assert_eq!(bytes(&Unit::Motor(MotorUnit::Gaze)), [1, 3]);
}

/// The lists `ALL` are written by hand. Reading back every number finds each variant there is, so
/// one that is missing from its list, or in another order, fails here without being named.
#[test]
fn the_lists_of_units_miss_none() {
    for (position, unit) in SensorUnit::ALL.iter().enumerate() {
        assert_eq!(postcard::from_bytes::<SensorUnit>(&[position as u8]).as_ref(), Ok(unit));
    }
    assert!(
        postcard::from_bytes::<SensorUnit>(&[SensorUnit::ALL.len() as u8]).is_err(),
        "a sensor is missing from ALL"
    );
    for (position, unit) in MotorUnit::ALL.iter().enumerate() {
        assert_eq!(postcard::from_bytes::<MotorUnit>(&[position as u8]).as_ref(), Ok(unit));
    }
    assert!(
        postcard::from_bytes::<MotorUnit>(&[MotorUnit::ALL.len() as u8]).is_err(),
        "a motor is missing from ALL"
    );
}

#[test]
fn codings_keep_their_bytes() {
    assert_eq!(bytes(&AreaCoding::Boolean), [0]);
    assert_eq!(bytes(&AreaCoding::Picture { frames: Frames::Absolute }), [2, 0]);
    assert_eq!(bytes(&AreaCoding::Picture { frames: Frames::Incremental }), [2, 1]);
    assert_eq!(bytes(&AreaCoding::Grid { frames: Frames::Absolute }), [3, 0]);
    assert_eq!(bytes(&AreaCoding::Grid { frames: Frames::Incremental }), [3, 1]);
    let schemas = [
        (PoseSchema::HumanBody, 0u8),
        (PoseSchema::HumanHand, 1),
        (PoseSchema::HumanFace, 2),
        (PoseSchema::Quadruped, 3),
        (PoseSchema::Avian, 4),
        (PoseSchema::Arthropod, 5),
        (PoseSchema::Object6DoF, 6),
        (PoseSchema::Custom, 7),
    ];
    for (schema, number) in schemas {
        assert_eq!(
            bytes(&AreaCoding::Pose {
                frames: Frames::Absolute,
                schema
            }),
            [4, 0, number]
        );
        assert_eq!(
            bytes(&AreaCoding::Pose {
                frames: Frames::Incremental,
                schema
            }),
            [4, 1, number]
        );
    }
    let percentage = |values, signed, frames, placement| {
        bytes(&AreaCoding::Percentage {
            values,
            signed,
            frames,
            placement,
        })
    };
    assert_eq!(percentage(ValueCount::One, false, Frames::Absolute, Placement::Linear), [1, 0, 0, 0, 0]);
    assert_eq!(percentage(ValueCount::Two, false, Frames::Absolute, Placement::Linear), [1, 1, 0, 0, 0]);
    assert_eq!(percentage(ValueCount::Three, true, Frames::Absolute, Placement::Linear), [1, 2, 1, 0, 0]);
    assert_eq!(
        percentage(ValueCount::Four, false, Frames::Incremental, Placement::Linear),
        [1, 3, 0, 1, 0]
    );
    assert_eq!(
        percentage(ValueCount::One, false, Frames::Absolute, Placement::Fractional),
        [1, 0, 0, 0, 1]
    );
    assert_eq!(
        percentage(ValueCount::Four, true, Frames::Incremental, Placement::Fractional),
        [1, 3, 1, 1, 1]
    );
}

#[test]
fn every_percentage_coding_is_one_tag_and_four_small_numbers() {
    let counts = [
        (ValueCount::One, 0u8),
        (ValueCount::Two, 1),
        (ValueCount::Three, 2),
        (ValueCount::Four, 3),
    ];
    for (values, count) in counts {
        for signed in [false, true] {
            for (frames, frame_number) in [(Frames::Absolute, 0u8), (Frames::Incremental, 1)] {
                for (placement, placement_number) in [(Placement::Linear, 0u8), (Placement::Fractional, 1)] {
                    let coding = AreaCoding::Percentage {
                        values,
                        signed,
                        frames,
                        placement,
                    };
                    assert_eq!(bytes(&coding), [1, count, u8::from(signed), frame_number, placement_number]);
                    assert_eq!(values.count(), u32::from(count) + 1);
                }
            }
        }
    }
}

#[test]
fn a_full_unit_area_keeps_its_bytes() {
    let sensor = UnitArea::new(
        UnitAreaRole::Sensor {
            unit: SensorUnit::RawImu,
            hold_last_frame: true,
        },
        2,
        0x0102,
        NonZeroU16::new(3),
        AreaCoding::Percentage {
            values: ValueCount::Three,
            signed: true,
            frames: Frames::Absolute,
            placement: Placement::Fractional,
        },
    )
    .expect("the unit has three areas");
    // sensor role, unit 9, holds; area 2; group 0x0102 as a varint; Some(3); the coding
    assert_eq!(bytes(&sensor), [0, 9, 1, 2, 0x82, 0x02, 1, 3, 1, 2, 1, 0, 1]);

    let motor = UnitArea::new(
        UnitAreaRole::Motor {
            unit: MotorUnit::PositionalServo,
        },
        1,
        0,
        None,
        AreaCoding::Percentage {
            values: ValueCount::One,
            signed: false,
            frames: Frames::Incremental,
            placement: Placement::Linear,
        },
    )
    .expect("the unit has three areas");
    assert_eq!(bytes(&motor), [1, 1, 1, 0, 0, 1, 0, 0, 1, 0]);

    for area in [sensor, motor] {
        let mut buffer = [0u8; 64];
        let written = postcard::to_slice(&area, &mut buffer).expect("fits");
        let back: UnitArea = postcard::from_bytes(written).expect("reads back");
        assert_eq!(back, area);
    }
}

#[test]
fn a_request_keeps_its_bytes() {
    let request = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::RawImu));
    // sensor, unit 9; group 0; one channel; absolute; linear; no hold; nine sizes, none given; no pose schema
    assert_eq!(bytes(&request), [0, 9, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let request = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::Gaze))
        .with_group(300)
        .with_channels(NonZeroU16::new(2).expect("not 0"))
        .with_frames(Frames::Incremental)
        .with_placement(Placement::Fractional)
        .with_channel_size(1, [1, 1, 5])
        .expect("gaze has two areas");
    // motor, unit 3; group 300 = 0xAC 0x02; two channels; incremental; fractional; no hold;
    // no size for area 0, [1, 1, 5] for area 1, none for the rest; no pose schema
    assert_eq!(bytes(&request), [1, 3, 0xAC, 0x02, 2, 1, 1, 0, 0, 1, 1, 1, 5, 0, 0, 0, 0, 0, 0, 0, 0]);
    let back: CorticalUnitSpawnRequest = postcard::from_bytes(&bytes(&request)).expect("reads back");
    assert_eq!(back, request);
}

#[test]
fn a_request_with_every_field_set_keeps_its_bytes() {
    let request = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::RawImu))
        .with_group(300)
        .with_channels(NonZeroU16::new(3).expect("not 0"))
        .with_frames(Frames::Incremental)
        .with_placement(Placement::Fractional)
        .with_hold_last_frame(false)
        .with_channel_size(0, [6, 1, 200])
        .and_then(|request| request.with_channel_size(1, [6, 1, 7]))
        .and_then(|request| request.with_channel_size(2, [6, 1, 1000]))
        .expect("Raw IMU has three areas");
    // sensor, unit 9; group 300 = 0xAC 0x02; three channels; incremental; fractional; hold: Some(false);
    // sizes [6, 1, 200] (200 = 0xC8 0x01), [6, 1, 7], [6, 1, 1000] (1000 = 0xE8 0x07), then six with none; no pose schema
    let expected = [
        0, 9, 0xAC, 0x02, 3, 1, 1, 1, 0, //
        1, 6, 1, 0xC8, 0x01, //
        1, 6, 1, 7, //
        1, 6, 1, 0xE8, 0x07, //
        0, 0, 0, 0, 0, 0, //
        0,
    ];
    assert_eq!(bytes(&request), expected);
    let back: CorticalUnitSpawnRequest = postcard::from_bytes(&expected).expect("reads back");
    assert_eq!(back, request);
}

#[test]
fn a_saved_area_the_unit_does_not_have_does_not_read() {
    // Infrared has one area: area 1 must be refused, as it is by `UnitArea::new`
    let bytes = [0u8, 0, 1, 1, 0, 0, 0, 0, 0, 0];
    assert!(postcard::from_bytes::<UnitArea>(&bytes).is_err());
    let bytes = [0u8, 0, 1, 0, 0, 0, 0, 0, 0, 0];
    assert!(postcard::from_bytes::<UnitArea>(&bytes).is_ok());
}
