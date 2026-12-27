#![cfg(feature = "legacy-genomes")]

use core::num::NonZeroU16;
use crate::feagi_genome::genome_worker::genome_server::requests::unit_codes;
use crate::feagi_io_units::{AreaCoding, Frames, MotorUnit, Placement, PoseSchema, SensorUnit, Unit, UnitAreaError, UnitAreaRole, ValueCount};
use crate::migrator_legacy_v7::io_ids::{IdLayout, LegacyIdError, code, unit_area_from_id, unit_from_code};
use serde::Deserialize;

/// Signed, three values, incremental, fractional: coding 7 with bits 8 and 9
const THREE_SIGNED: AreaCoding = AreaCoding::Percentage {
    values: ValueCount::Three,
    signed: true,
    frames: Frames::Incremental,
    placement: Placement::Fractional,
};

#[test]
fn today_the_area_is_in_the_flags_and_the_group_in_two_bytes() {
    // Raw IMU, area 2: flags = coding 7 | area 2 << 4 | bit 8 | bit 9 = 0x0327. Group 0x0102
    let id = [b'i', b'r', b'i', b'm', 0x27, 0x03, 0x02, 0x01];
    let area = unit_area_from_id(id, IdLayout::Today, None, None).expect("reads");
    assert_eq!(area.unit(), Unit::Sensor(SensorUnit::RawImu));
    assert_eq!(area.area(), 2);
    assert_eq!(area.group(), 0x0102);
    assert_eq!(area.coding(), THREE_SIGNED);
    assert_eq!(area.channels(), None);
    // A sensor of changes never holds, whatever is said of it
    assert!(!area.hold_last_frame());
    let asked = unit_area_from_id(id, IdLayout::Today, None, Some(true)).expect("reads");
    assert!(!asked.hold_last_frame());
}

#[test]
fn earlier_the_area_is_byte_six_and_the_group_byte_seven() {
    // The same area: coding takes flag bits 0 to 7 (7), the area is byte 6, the group byte 7
    let id = [b'i', b'r', b'i', b'm', 0x07, 0x03, 0x02, 0x01];
    let area = unit_area_from_id(id, IdLayout::Earlier, None, None).expect("reads");
    assert_eq!((area.area(), area.group()), (2, 1));
    assert_eq!(area.coding(), THREE_SIGNED);
    // The same bytes read as today's layout are another area of another group
    let today = unit_area_from_id(id, IdLayout::Today, None, None).expect("reads");
    assert_eq!((today.area(), today.group(), today.coding()), (0, 0x0102, THREE_SIGNED));
}

#[test]
fn earlier_the_flag_bits_4_to_7_belong_to_the_coding_and_name_none() {
    for bit in 4..=7u32 {
        let [low, high] = (1u16 << bit).to_le_bytes();
        // Raw IMU, coding bits 0 to 3 clear, one of the bits 4 to 7 set
        let id = [b'i', b'r', b'i', b'm', low, high, 0, 0];
        let number = u8::try_from(1u16 << bit).expect("fits a byte");
        assert_eq!(
            unit_area_from_id(id, IdLayout::Earlier, None, None).err(),
            Some(LegacyIdError::UnknownCoding(number)),
            "bit {bit}"
        );
        // The same bytes in today's layout hold the area number there: 1, 2, 4 and 8. Raw IMU has three areas
        let today = unit_area_from_id(id, IdLayout::Today, None, None);
        match bit {
            4 | 5 => assert_eq!(today.expect("the area exists").area(), 1 << (bit - 4)),
            _ => assert!(matches!(today.err(), Some(LegacyIdError::NoSuchArea(_))), "bit {bit}"),
        }
    }
}

#[test]
fn channels_and_holding_are_taken_over() {
    let id = [b'i', b'i', b'n', b'f', 0x01, 0x00, 0x00, 0x00];
    let channels = NonZeroU16::new(4);
    let default = unit_area_from_id(id, IdLayout::Today, channels, None).expect("reads");
    assert_eq!(default.channels(), channels);
    assert_eq!(
        default.role(),
        UnitAreaRole::Sensor {
            unit: SensorUnit::Infrared,
            hold_last_frame: true
        }
    );
    let off = unit_area_from_id(id, IdLayout::Today, None, Some(false)).expect("reads");
    assert!(!off.hold_last_frame());
    // The vision unit does not hold by default, and a motor never does
    let vision = [b'i', b'i', b'm', b'g', 0x09, 0x00, 0x00, 0x00];
    assert!(!unit_area_from_id(vision, IdLayout::Today, None, None).expect("reads").hold_last_frame());
    assert_eq!(
        unit_area_from_id(vision, IdLayout::Today, None, Some(true)).expect("reads").coding(),
        AreaCoding::Picture { frames: Frames::Absolute }
    );
    let motor = [b'o', b'p', b's', b'e', 0x01, 0x00, 0x00, 0x00];
    assert!(
        !unit_area_from_id(motor, IdLayout::Today, None, Some(true))
            .expect("reads")
            .hold_last_frame()
    );
}

/// The REST calls name units and codings by the letters and numbers of the old IDs too, and have their own table of them
#[test]
fn the_rest_calls_have_the_same_letters_and_numbers() {
    for unit in unit_codes::sensors().chain(unit_codes::motors()) {
        let key = unit_codes::unit_key(unit).as_bytes();
        assert_eq!(key[1..], code(unit));
        for area in 0..unit.definition().areas.len() {
            for coding in unit_codes::codings_of_area(unit, area) {
                let area_flags = u16::try_from(area).expect("few areas") << 4;
                let [low, high] = (unit_codes::coding_number(coding) | area_flags).to_le_bytes();
                let read = unit_area_from_id([key[0], key[1], key[2], key[3], low, high, 0, 0], IdLayout::Today, None, None).expect("reads");
                assert_eq!((read.unit(), usize::from(read.area()), read.coding()), (unit, area, coding));
            }
        }
    }
}

#[test]
fn what_cannot_be_read_says_why() {
    let id = |direction: u8, code: &[u8; 3], flags: u16| {
        let [low, high] = flags.to_le_bytes();
        [direction, code[0], code[1], code[2], low, high, 0, 0]
    };
    let read = |id| unit_area_from_id(id, IdLayout::Today, None, None).err();
    assert_eq!(read(id(b'x', b"inf", 1)), Some(LegacyIdError::WrongDirection(b'x')));
    assert_eq!(read(id(b'i', b"zzz", 1)), Some(LegacyIdError::UnknownUnit(*b"zzz")));
    // A motor code under the sensor direction, and the other way round
    assert_eq!(read(id(b'i', b"mot", 1)), Some(LegacyIdError::UnknownUnit(*b"mot")));
    assert_eq!(read(id(b'o', b"inf", 1)), Some(LegacyIdError::UnknownUnit(*b"inf")));
    assert_eq!(read(id(b'i', b"inf", 12)), Some(LegacyIdError::UnknownCoding(12)));
    // Infrared has one area: number 1 is not there
    let error = UnitAreaError::NoSuchArea {
        unit: Unit::Sensor(SensorUnit::Infrared),
        area: 1,
        areas_of_unit: 1,
    };
    assert_eq!(read(id(b'i', b"inf", 1 | (1 << 4))), Some(LegacyIdError::NoSuchArea(error)));
    // In the earlier layout the coding takes all of the low byte
    let earlier = |flags: u16| unit_area_from_id(id(b'i', b"inf", flags), IdLayout::Earlier, None, None).err();
    assert_eq!(earlier(0x10), Some(LegacyIdError::UnknownCoding(16)));
    assert!(earlier(0x01).is_none());
}

#[test]
fn codes_are_unique_per_direction_and_found_again() {
    let sensors = SensorUnit::ALL.iter().map(|unit| Unit::Sensor(*unit));
    let motors = MotorUnit::ALL.iter().map(|unit| Unit::Motor(*unit));
    for (direction, units) in [(b'i', sensors.collect::<Vec<_>>()), (b'o', motors.collect::<Vec<_>>())] {
        for unit in &units {
            assert_eq!(unit_from_code(direction, code(*unit)), Some(*unit));
            assert_eq!(units.iter().filter(|other| code(**other) == code(*unit)).count(), 1);
        }
    }
    assert_eq!(unit_from_code(b'x', *b"inf"), None);
}

#[test]
fn the_codings_of_the_numbers() {
    let coding = |number: u16, flags: u16| {
        let [low, high] = (number | flags).to_le_bytes();
        unit_area_from_id([b'i', b'i', b'n', b'f', low, high, 0, 0], IdLayout::Today, None, None).map(|area| area.coding())
    };
    assert_eq!(coding(0, 0), Ok(AreaCoding::Boolean));
    let linear = |values, signed| AreaCoding::Percentage {
        values,
        signed,
        frames: Frames::Absolute,
        placement: Placement::Linear,
    };
    assert_eq!(coding(1, 0), Ok(linear(ValueCount::One, false)));
    assert_eq!(coding(4, 0), Ok(linear(ValueCount::Four, false)));
    assert_eq!(coding(5, 0), Ok(linear(ValueCount::One, true)));
    assert_eq!(coding(8, 0), Ok(linear(ValueCount::Four, true)));
    assert_eq!(coding(9, 1 << 8), Ok(AreaCoding::Picture { frames: Frames::Incremental }));
    assert_eq!(coding(10, 0), Ok(AreaCoding::Grid { frames: Frames::Absolute }));
    assert_eq!(coding(10, 1 << 8), Ok(AreaCoding::Grid { frames: Frames::Incremental }));
    // a pose carries its body schema in flag bits 10 to 12
    let pose = |schema| {
        Ok(AreaCoding::Pose {
            frames: Frames::Absolute,
            schema,
        })
    };
    assert_eq!(coding(11, 0), pose(PoseSchema::HumanBody));
    assert_eq!(coding(11, 1 << 10), pose(PoseSchema::HumanHand));
    assert_eq!(coding(11, 2 << 10), pose(PoseSchema::HumanFace));
    assert_eq!(coding(11, 3 << 10), pose(PoseSchema::Quadruped));
    assert_eq!(coding(11, 4 << 10), pose(PoseSchema::Avian));
    assert_eq!(coding(11, 5 << 10), pose(PoseSchema::Arthropod));
    assert_eq!(coding(11, 6 << 10), pose(PoseSchema::Object6DoF));
    assert_eq!(coding(11, 7 << 10), pose(PoseSchema::Custom));
    assert_eq!(coding(12, 0), Err(LegacyIdError::UnknownCoding(12)));
}

#[test]
fn the_pin_outputs_have_their_letters() {
    assert_eq!(code(Unit::Motor(MotorUnit::DigitalGpioOutput)), *b"dgp");
    assert_eq!(code(Unit::Motor(MotorUnit::AnalogGpioOutput)), *b"agp");
}

#[test]
fn the_sound_units_have_their_letters_and_old_ids_read() {
    assert_eq!(code(Unit::Sensor(SensorUnit::AudioInput)), *b"aud");
    assert_eq!(code(Unit::Sensor(SensorUnit::MidiInput)), *b"mid");
    assert_eq!(code(Unit::Motor(MotorUnit::AudioOutput)), *b"aud");
    assert_eq!(code(Unit::Motor(MotorUnit::MidiOutput)), *b"mid");
    // the expression area of a MIDI input, fractional: area 1 and coding 1, with the fractional bit
    let expression = unit_area_from_id([b'i', b'm', b'i', b'd', 0x11, 0x02, 0x02, 0x01], IdLayout::Today, None, None).expect("reads");
    assert_eq!(expression.unit(), Unit::Sensor(SensorUnit::MidiInput));
    assert_eq!((expression.area(), expression.group()), (1, 0x0102));
    assert_eq!(
        expression.coding(),
        AreaCoding::Percentage {
            values: ValueCount::One,
            signed: false,
            frames: Frames::Absolute,
            placement: Placement::Fractional
        }
    );
    assert!(!expression.hold_last_frame());
    let notes = unit_area_from_id([b'o', b'm', b'i', b'd', 0x0A, 0x00, 0, 0], IdLayout::Today, None, None).expect("reads");
    assert_eq!((notes.unit(), notes.area()), (Unit::Motor(MotorUnit::MidiOutput), 0));
    assert_eq!(notes.coding(), AreaCoding::Grid { frames: Frames::Absolute });
}

#[test]
fn the_grid_units_have_their_letters_and_old_ids_read() {
    assert_eq!(code(Unit::Sensor(SensorUnit::MiscInput)), *b"mis");
    assert_eq!(code(Unit::Sensor(SensorUnit::TextInput)), *b"ten");
    assert_eq!(code(Unit::Sensor(SensorUnit::DepthMap)), *b"dpt");
    assert_eq!(code(Unit::Sensor(SensorUnit::ObjectSegmentationInput)), *b"seg");
    assert_eq!(code(Unit::Motor(MotorUnit::MiscOutput)), *b"mis");
    assert_eq!(code(Unit::Motor(MotorUnit::TextOutput)), *b"ten");
    assert_eq!(code(Unit::Motor(MotorUnit::ObjectSegmentationOutput)), *b"seg");
    assert_eq!(code(Unit::Motor(MotorUnit::PoseEstimation)), *b"pos");
    // a pose output of the hand schema, group 0x0102
    let pose = unit_area_from_id([b'o', b'p', b'o', b's', 0x0B, 0x04, 0x02, 0x01], IdLayout::Today, None, None).expect("reads");
    assert_eq!(pose.unit(), Unit::Motor(MotorUnit::PoseEstimation));
    assert_eq!(pose.group(), 0x0102);
    assert_eq!(
        pose.coding(),
        AreaCoding::Pose {
            frames: Frames::Absolute,
            schema: PoseSchema::HumanHand
        }
    );
    let misc = unit_area_from_id([b'i', b'm', b'i', b's', 0x0A, 0x00, 0, 0], IdLayout::Today, None, None).expect("reads");
    assert_eq!(misc.coding(), AreaCoding::Grid { frames: Frames::Absolute });
    assert!(misc.hold_last_frame());
}

#[test]
fn the_picture_units_have_their_letters_and_old_ids_read() {
    assert_eq!(code(Unit::Sensor(SensorUnit::SegmentedVision)), *b"svi");
    assert_eq!(code(Unit::Sensor(SensorUnit::SimpleVision)), *b"img");
    assert_eq!(code(Unit::Motor(MotorUnit::SimpleVisionOutput)), *b"img");
    // the centre of Segmented Vision, group 0x0102: coding 9 (picture), area 4, absolute
    let centre = unit_area_from_id([b'i', b's', b'v', b'i', 0x49, 0x00, 0x02, 0x01], IdLayout::Today, None, None).expect("reads");
    assert_eq!(centre.unit(), Unit::Sensor(SensorUnit::SegmentedVision));
    assert_eq!((centre.area(), centre.group()), (4, 0x0102));
    assert_eq!(centre.coding(), AreaCoding::Picture { frames: Frames::Absolute });
    assert!(!centre.hold_last_frame());
    // the same area in the earlier layout has its area number in byte 6 and its group in byte 7
    let earlier = unit_area_from_id([b'i', b's', b'v', b'i', 0x09, 0x00, 0x04, 0x07], IdLayout::Earlier, None, None).expect("reads");
    assert_eq!((earlier.area(), earlier.group()), (4, 7));
    // area 9 does not exist
    assert!(unit_area_from_id([b'i', b's', b'v', b'i', 0x99, 0x00, 0, 0], IdLayout::Today, None, None).is_err());
    // the picture output of a motor has one area
    let motor = unit_area_from_id([b'o', b'i', b'm', b'g', 0x09, 0x00, 0, 0], IdLayout::Today, None, None).expect("reads");
    assert_eq!(motor.unit(), Unit::Motor(MotorUnit::SimpleVisionOutput));
}

// The old core's own IDs, from the fixture that `feagi_io_units` compares its table of units with

/// The group that the fixture's IDs were made with
const FIXTURE_GROUP: u16 = 0x0102;

#[derive(Deserialize)]
struct Fixture {
    units: Vec<OldUnit>,
}

#[derive(Deserialize)]
struct OldUnit {
    direction: String,
    old_variant: String,
    code: String,
    ids: Vec<OldIds>,
}

#[derive(Deserialize)]
struct OldIds {
    frames: String,
    placement: String,
    schema: String,
    bytes: Vec<[u8; 8]>,
}

/// The schema the fixture names.
fn schema_named(name: &str) -> PoseSchema {
    match name {
        "HumanBody" => PoseSchema::HumanBody,
        "HumanHand" => PoseSchema::HumanHand,
        "HumanFace" => PoseSchema::HumanFace,
        "Quadruped" => PoseSchema::Quadruped,
        "Avian" => PoseSchema::Avian,
        "Arthropod" => PoseSchema::Arthropod,
        "Object6DoF" => PoseSchema::Object6DoF,
        "Custom" => PoseSchema::Custom,
        other => panic!("no schema is called {other}"),
    }
}

#[test]
fn the_ids_of_the_old_core_read_into_the_table() {
    let fixture: Fixture = serde_json::from_str(include_str!("../../feagi_io_units/tests/data/old_definitions.json")).expect("the fixture reads");
    let mut compared = 0;
    let mut differences = Vec::new();
    for old in &fixture.units {
        let direction = if old.direction == "sensor" { b'i' } else { b'o' };
        let letters: [u8; 3] = old.code.as_bytes().try_into().expect("codes have three letters");
        let unit = unit_from_code(direction, letters).expect("every old unit is in the table");
        let new = unit.definition();
        for ids in &old.ids {
            let frames = if ids.frames == "Absolute" {
                Frames::Absolute
            } else {
                Frames::Incremental
            };
            let placement = if ids.placement == "Linear" {
                Placement::Linear
            } else {
                Placement::Fractional
            };
            for (index, bytes) in ids.bytes.iter().enumerate() {
                let Some(new_area) = new.areas.get(index) else { continue };
                let what = format!("{} {}: area {index} {frames:?} {placement:?}", old.direction, old.old_variant);
                // the table gives a pose the human body, the ID says which schema it is
                let coding = match new_area.coding.resolve(frames, placement) {
                    AreaCoding::Pose { frames, .. } => AreaCoding::Pose {
                        frames,
                        schema: schema_named(&ids.schema),
                    },
                    other => other,
                };
                match unit_area_from_id(*bytes, IdLayout::Today, None, None) {
                    Ok(read) => {
                        compared += 4;
                        let read = (read.unit(), usize::from(read.area()), read.group(), read.coding());
                        let expected = (unit, index, FIXTURE_GROUP, coding);
                        if read != expected {
                            differences.push(format!("{what}: new {read:?}, old {expected:?}"));
                        }
                    }
                    Err(error) => differences.push(format!("{what}: the old ID does not read: {error}")),
                }
            }
        }
    }
    println!("compared {compared} values of old IDs, {} differences", differences.len());
    assert!(compared >= 600);
    assert!(differences.is_empty(), "{differences:#?}");
}

// Nothing an old file can hold may stop the program

/// A small generator with a fixed seed, so a failure can be repeated
struct XorShift(u64);

impl XorShift {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// Mostly zeros and ones, because the tags of the enums and options are made of them
    fn byte(&mut self) -> u8 {
        let n = self.next();
        let more = (n >> 8) as u8;
        match n % 10 {
            0..=4 => 0,
            5 | 6 => 1,
            7 => more % 14,
            8 => more % 5 + 2,
            _ => more,
        }
    }
}

#[test]
fn every_flag_value_with_every_code_reads_without_a_panic() {
    let mut random = XorShift(0x1234_5678_9ABC_DEF1);
    let sensors = SensorUnit::ALL.iter().map(|unit| (b'i', code(Unit::Sensor(*unit))));
    let motors = MotorUnit::ALL.iter().map(|unit| (b'o', code(Unit::Motor(*unit))));
    let codes: Vec<(u8, [u8; 3])> = sensors.chain(motors).chain([(b'i', *b"???"), (b'x', *b"inf")]).collect();
    let (mut read, mut refused) = (0u64, 0u64);
    for flags in 0..=u16::MAX {
        let [low, high] = flags.to_le_bytes();
        for (direction, code) in &codes {
            let [six, seven] = [random.byte(), random.byte()];
            let id = [*direction, code[0], code[1], code[2], low, high, six, seven];
            for layout in [IdLayout::Today, IdLayout::Earlier] {
                match unit_area_from_id(id, layout, None, None) {
                    Ok(_) => read += 1,
                    Err(error) => {
                        refused += 1;
                        assert!(!error.to_string().is_empty());
                    }
                }
            }
        }
    }
    println!("read {read} IDs and refused {refused}");
    assert!(read > 0 && refused > 0);
}
