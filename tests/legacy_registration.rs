//! The `device_registrations` JSON of the old core against the requests for units it stands for
#![cfg(feature = "std")]

use core::num::NonZeroU16;
use feagi_core::runtimes::brain_server::agent_unit::{AgentChannel, AgentRange, AgentUnit};
use feagi_core::runtimes::brain_server::old_formats::registration::{LegacyImport, LegacyRefusal, LegacyRegistration, LegacyUnitAreas};
use feagi_genome::basis::cortical_unit::{AreaCoding, CorticalUnitSpawnRequest, Frames, MotorUnit, Placement, RequestError, SensorUnit, Unit};
use feagi_io_units::{GivenName, NewArea, PoseSchema};
use serde_json::{json, Value};

fn read(blob: &Value) -> LegacyImport {
    serde_json::from_value::<LegacyRegistration>(blob.clone()).unwrap().units()
}

fn sizes(unit: &LegacyUnitAreas) -> Vec<[u32; 3]> {
    unit.unit.request.check().unwrap().areas(0).map(|area| area.size()).collect()
}

/// What new areas of the unit are called
fn names(unit: &LegacyUnitAreas) -> Vec<String> {
    let areas = unit.unit.request.check().unwrap().areas(0).collect::<Vec<_>>();
    let name = |area: &NewArea| match &unit.unit.name {
        Some(given) => area.name_from(&GivenName::new(given).unwrap()).to_string(),
        None => area.name().to_string(),
    };
    areas.iter().map(name).collect()
}

fn unnamed(requests: &[CorticalUnitSpawnRequest]) -> Vec<AgentUnit> {
    requests.iter().map(|request| AgentUnit::new(*request)).collect()
}

fn channels(count: usize) -> Value {
    Value::Array(
        (0..count)
            .map(|_| json!({"friendly_name": null, "device_properties": {}, "channel_index_override": null, "pipeline_stages": []}))
            .collect(),
    )
}

fn flags(frames: &str) -> Value {
    json!({"frame_change_handling": frames, "percentage_neuron_positioning": "Linear"})
}

fn resolution(side: u32) -> Value {
    json!({"width": side, "height": side})
}

#[test]
fn vision_and_segmented_vision() {
    let mut resolutions = serde_json::Map::new();
    for name in [
        "lower_left",
        "lower_middle",
        "lower_right",
        "middle_left",
        "middle_right",
        "upper_left",
        "upper_middle",
        "upper_right",
    ] {
        resolutions.insert(name.to_string(), resolution(32));
    }
    resolutions.insert("center".to_string(), resolution(128));
    let import = read(&json!({
        "input_units_and_encoder_properties": {
            "Vision": [[
                {"friendly_name": "head_camera", "cortical_unit_index": 0, "frame_change_handling": "Absolute", "device_grouping": [{"id": 0}]},
                {"CartesianPlane": {"image_resolution": {"width": 64, "height": 48}, "color_space": "Gamma", "color_channel_layout": "RGB"}}
            ]],
            "SegmentedVision": [[
                {"friendly_name": "rear_camera", "cortical_unit_index": 1, "frame_change_handling": "Absolute", "device_grouping": [{"id": 0}]},
                {"segment_xy_resolutions": resolutions, "center_color_channel": "RGB", "peripheral_color_channels": "GrayScale"}
            ]]
        },
        "feedbacks": {}
    }));
    assert_eq!(import.refused, vec![]);
    let [segmented, vision] = import.units.as_slice() else {
        panic!("two units, got {:?}", import.units)
    };
    assert_eq!(vision.unit.request.unit(), Unit::Sensor(SensorUnit::SimpleVision));
    assert_eq!(sizes(vision), [[64, 48, 3]]);
    assert_eq!(names(vision), ["head_camera"]);
    assert_eq!(segmented.unit.request.group(), 1);
    let parts = sizes(segmented);
    assert_eq!((parts.len(), parts[0], parts[4]), (9, [32, 32, 1], [128, 128, 3]));
    assert_eq!(names(segmented)[4], "rear_camera-4");
}

#[test]
fn servos_sensors_and_motors() {
    let import = read(&json!({
        "input_units_and_encoder_properties": {
            "Servo": [[
                {"friendly_name": null, "cortical_unit_index": 2, "io_configuration_flags": flags("Absolute"), "device_grouping": channels(6)},
                {"Percentage": [{"value": 20}, "Linear", false, "D1"]}
            ]],
            "RawIMU": [[
                {"cortical_unit_index": 0, "io_configuration_flags": flags("Absolute"), "device_grouping": channels(1)},
                {"Percentage": [{"value": 10}, "Linear", true, "D3"]}
            ]]
        },
        "output_units_and_decoder_properties": {
            "PositionalServo": [[
                {"friendly_name": "left_leg", "cortical_unit_index": 0, "frame_change_handling": "Absolute", "device_grouping": channels(3)},
                {"PositionalServoTargetSpeed": [{"value": 40}, "Linear", [0.5, 0.5, 0.5], 0.125]}
            ]],
            "RotaryMotor": [[
                {"cortical_unit_index": 1, "frame_change_handling": "Incremental", "percentage_neuron_positioning": "Linear",
                 "device_grouping": [{"device_properties": {"bundle_id": "wheels"}}, {}]},
                {"Percentage": [{"value": 10}, "Linear", true, "D1"]}
            ]],
            "MiscData": [[
                {"cortical_unit_index": 0, "io_configuration_flags": flags("Absolute"), "device_grouping": channels(2)},
                {"MiscData": {"width": 4, "height": 2, "depth": 3}}
            ]]
        },
        "feedbacks": {"registered_feedbacks": []}
    }));
    assert_eq!(import.refused, vec![]);
    let [misc, servo, rotary, imu, encoder] = import.units.as_slice() else {
        panic!("five units, got {:?}", import.units)
    };
    assert_eq!(sizes(misc), [[8, 2, 3]]);
    assert_eq!(names(misc), ["Miscellaneous Output-0-0"]);
    assert_eq!(servo.unit.request.unit(), Unit::Motor(MotorUnit::PositionalServo));
    assert_eq!(sizes(servo), [[3, 1, 40], [6, 1, 40], [3, 1, 40]]);
    assert_eq!(names(servo), ["left_leg-0", "left_leg-1", "left_leg Speed"]);
    assert_eq!(rotary.unit.request.frames(), Frames::Incremental);
    assert_eq!(rotary.unit.request.placement(), Placement::Linear);
    assert_eq!(sizes(rotary), [[2, 1, 9]]);
    assert_eq!(names(rotary), ["wheels"]);
    assert_eq!(sizes(imu), [[6, 1, 10]; 3]);
    assert_eq!(names(imu), ["Raw IMU-0-0", "Raw IMU-0-1", "Raw IMU-0-2"]);
    assert_eq!(sizes(encoder), [[6, 1, 20]]);
    assert_eq!(names(encoder), ["Servo Encoder-2-0"]);
}

#[test]
fn what_cannot_be_asked_for_is_listed() {
    let unit =
        |index: u16, count: usize| json!({"cortical_unit_index": index, "frame_change_handling": "Absolute", "device_grouping": channels(count)});
    let import = read(&json!({
        "input_units_and_encoder_properties": {
            "Lidar": [[unit(0, 1), {}]],
            "Infrared": [[unit(0, 2), {}], [unit(1, 1), null]],
            "Shock": [[{"cortical_unit_index": 0, "device_grouping": channels(1), "friendly_name": null}, {}], [{"new_key": 1}, {}]]
        },
        "output_units_and_decoder_properties": {
            "RotaryMotor": [[{"cortical_unit_index": 0, "frame_change_handling": "Absolute", "percentage_neuron_positioning": "Fractional",
                              "device_grouping": channels(1)}, {}]]
        }
    }));
    let reasons: Vec<_> = import.refused.iter().map(|refused| (refused.key.as_str(), refused.reason)).collect();
    assert_eq!(
        reasons,
        [
            // The old core made this area one column wide per motor, and a signed fractional value needs two
            (
                "RotaryMotor",
                LegacyRefusal::Request(RequestError::TooNarrow {
                    area: 0,
                    width: 1,
                    needed: 2
                })
            ),
            ("Infrared", LegacyRefusal::SharedColumns),
            ("Lidar", LegacyRefusal::UnknownKind),
            ("Shock", LegacyRefusal::Frames),
            ("Shock", LegacyRefusal::NoIndex),
        ]
    );
    assert_eq!(import.units.len(), 1);
}

#[test]
fn requests_written_out_are_read_back() {
    let two = NonZeroU16::new(2).unwrap();
    let requests = [
        CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PositionalServo)).with_channels(two),
        CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::MidiOutput)).with_group(1),
        CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::ServoEncoder))
            .with_channels(two)
            .with_hold_last_frame(false),
        CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::SmartImu)).with_placement(Placement::Fractional),
    ];
    let export = LegacyRegistration::from_units(&unnamed(&requests));
    let blob = serde_json::to_value(&export).unwrap();
    let import = read(&blob);
    assert_eq!(import.refused, vec![]);
    assert_eq!(import.units.len(), requests.len());
    for unit in &import.units {
        let original = requests.iter().find(|request| request.unit() == unit.unit.request.unit()).unwrap();
        assert!(
            original.check().unwrap().areas(0).eq(unit.unit.request.check().unwrap().areas(0)),
            "{:?}",
            unit.unit.request
        );
    }
}

/// Written out as JSON and read again
fn there_and_back(request: CorticalUnitSpawnRequest) -> CorticalUnitSpawnRequest {
    let export = LegacyRegistration::from_units(&unnamed(&[request]));
    let import = read(&serde_json::to_value(&export).unwrap());
    assert_eq!(import.refused, vec![], "{:?}", request.unit());
    let [unit] = import.units.as_slice() else {
        panic!("one unit, got {:?}", import.units)
    };
    unit.unit.request
}

/// The same request with every size the old settings can say changed by one
fn with_other_sizes(mut request: CorticalUnitSpawnRequest) -> CorticalUnitSpawnRequest {
    let definition = request.unit().definition();
    let areas: Vec<_> = request.check().unwrap().areas(0).collect();
    for (area, limits) in areas.iter().zip(definition.areas) {
        let mut size = area.size();
        let has_depth_only = matches!(area.unit_area().coding(), AreaCoding::Percentage { .. });
        for axis in if has_depth_only { 2..3 } else { 0..3 } {
            if size[axis] < limits.size_largest[axis] {
                size[axis] += 1;
            } else if size[axis] > limits.size_smallest[axis] {
                size[axis] -= 1;
            }
        }
        request = request.with_channel_size(area.unit_area().area(), size).unwrap();
    }
    request
}

#[test]
fn every_kind_is_the_same_after_writing_and_reading() {
    let sensors = SensorUnit::ALL.iter().map(|sensor| Unit::Sensor(*sensor));
    let motors = MotorUnit::ALL.iter().map(|motor| Unit::Motor(*motor));
    for unit in sensors.chain(motors) {
        for (frames, placement) in [
            (Frames::Absolute, Placement::Linear),
            (Frames::Absolute, Placement::Fractional),
            (Frames::Incremental, Placement::Linear),
            (Frames::Incremental, Placement::Fractional),
        ] {
            let mut request = CorticalUnitSpawnRequest::new(unit)
                .with_group(3)
                .with_frames(frames)
                .with_placement(placement);
            // The old settings give only the depth, and the old core took 8 by 8 for the rest
            if unit == Unit::Sensor(SensorUnit::AnalogGpio) {
                request = request.with_channel_size(0, [8, 8, 10]).unwrap();
            }
            if request.check().is_err() {
                assert_ne!((frames, placement), (Frames::Absolute, Placement::Linear), "{unit:?}");
                continue;
            }
            // The old core ignored the depth of rotary motors
            let other = if unit == Unit::Motor(MotorUnit::RotaryMotor) {
                request
            } else {
                with_other_sizes(request)
            };
            for asked in [request, other] {
                let read = there_and_back(asked);
                assert_eq!((read.group(), read.frames(), read.placement()), (3, frames, placement));
                let areas: Vec<_> = asked.check().unwrap().areas(0).collect();
                assert_eq!(read.check().unwrap().areas(0).collect::<Vec<_>>(), areas, "{unit:?}");
            }
        }
    }
}

#[test]
fn a_camera_is_written_in_the_old_form_without_its_color_space() {
    let camera = CorticalUnitSpawnRequest::new(Unit::Sensor(SensorUnit::SimpleVision))
        .with_channel_size(0, [64, 48, 3])
        .unwrap();
    let blob = serde_json::to_value(LegacyRegistration::from_units(&unnamed(&[camera]))).unwrap();
    assert_eq!(
        blob["input_units_and_encoder_properties"]["Vision"][0][1],
        json!({"CartesianPlane": {"image_resolution": {"width": 64, "height": 48}, "color_channel_layout": "RGB"}})
    );
}

#[test]
fn what_the_old_settings_cannot_say_is_left_out_and_the_unit_stays() {
    let of = |unit, area, size| CorticalUnitSpawnRequest::new(unit).with_channel_size(area, size).unwrap();
    let requests = [
        of(Unit::Motor(MotorUnit::PositionalServo), 1, [2, 1, 7]),
        of(Unit::Sensor(SensorUnit::SegmentedVision), 8, [32, 32, 3]),
        of(Unit::Motor(MotorUnit::Gaze), 0, [16, 16, 1]),
    ];
    let export = LegacyRegistration::from_units(&unnamed(&requests));
    let blob = serde_json::to_value(&export).unwrap();
    let motors = &blob["output_units_and_decoder_properties"];
    assert_eq!(motors["PositionalServo"][0][1], json!({}));
    assert_eq!(blob["input_units_and_encoder_properties"]["SegmentedVision"][0][1], json!({}));
    assert_eq!(motors["Gaze"][0][1], json!({"GazeProperties": [{"value": 1}, {"value": 10}, "Linear"]}));
    assert_eq!(motors["PositionalServo"][0][0]["cortical_unit_index"], 0);
}

#[test]
fn the_name_of_a_unit_comes_from_what_the_program_named() {
    let read_with = |kind: &str, unit_name: Value, bundle: Value, channel_name: Value| {
        let mut channel = channels(1);
        channel[0]["friendly_name"] = channel_name;
        channel[0]["device_properties"] = json!({ "bundle_id": bundle });
        let unit = json!({"friendly_name": unit_name, "cortical_unit_index": 0, "frame_change_handling": "Absolute", "device_grouping": channel});
        read(&json!({"output_units_and_decoder_properties": {kind: [[unit, {}]]}}))
    };
    let name = |import: LegacyImport| import.units[0].unit.name.clone();
    let long = json!("a".repeat(97));
    assert_eq!(
        name(read_with("Muscle", json!(" Arm "), json!("hand"), json!("Left"))).as_deref(),
        Some("Arm")
    );
    assert_eq!(
        name(read_with("Muscle", json!(" "), json!("hand"), json!("Left"))).as_deref(),
        Some("hand")
    );
    assert_eq!(
        name(read_with("Muscle", Value::Null, Value::Null, json!("Left"))).as_deref(),
        Some("Left")
    );
    assert_eq!(name(read_with("Muscle", Value::Null, long.clone(), Value::Null)), None);
    assert_eq!(
        name(read_with("SpatialPointer", json!("SpatialPointer_abs_0"), json!("hand"), Value::Null)),
        None
    );
    let import = read_with("Muscle", long, Value::Null, Value::Null);
    let left_out = &import.left_out[0];
    assert!(left_out.fault.to_string().starts_with("the unit's name is too long. Use at most 96 plain letters."));
    assert_eq!((left_out.channel, name(import)), (None, None));
}

fn text(text: &str) -> Option<String> {
    Some(text.to_owned())
}

#[test]
fn what_an_agent_says_is_the_same_after_writing_and_reading() {
    let servo = CorticalUnitSpawnRequest::new(Unit::Motor(MotorUnit::PositionalServo)).with_channels(3.try_into().unwrap());
    let range = AgentRange {
        value_at_0: -0.05,
        value_at_1: 1.5,
        unit_of_measure: "rad".to_owned(),
    };
    let unit = AgentUnit {
        name: text("Left arm"),
        step: Some(0.05),
        described_channels: vec![AgentChannel {
            channel: 2,
            name: text("Wrist"),
            joint: text("wrist_joint"),
            source: text("wrist_sensor"),
            actuator: text("tendon"),
            range: Some(range),
        }],
        ..AgentUnit::new(servo)
    };
    let written = serde_json::to_string(&LegacyRegistration::from_units(core::slice::from_ref(&unit))).unwrap();
    let blob: Value = serde_json::from_str(&written).unwrap();
    let entry = &blob["output_units_and_decoder_properties"]["PositionalServo"][0];
    let coder = &entry[1]["PositionalServoTargetSpeed"];
    assert_eq!((&coder[2], &coder[3]), (&json!([]), &json!(0.05)));
    let last = &entry[0]["device_grouping"][2];
    assert_eq!(last["device_properties"]["joint_name"], json!({"type": "String", "value": "wrist_joint"}));
    assert_eq!(last["physical_range"], json!({"value_at_0": -0.05, "value_at_1": 1.5, "unit": "rad"}));
    assert_eq!(last["channel_index_override"], Value::Null);
    let import = serde_json::from_str::<LegacyRegistration>(&written).unwrap().units();
    let read = AgentUnit {
        request: unit.request,
        ..import.units[0].unit.clone()
    };
    assert_eq!(read, unit);
}

#[test]
fn a_channel_is_the_one_whose_number_the_program_gave() {
    let read_with = |numbers: &[Value]| {
        let mut list = channels(numbers.len());
        for (place, number) in numbers.iter().enumerate() {
            list[place]["channel_index_override"] = number.clone();
            list[place]["friendly_name"] = json!(place.to_string());
        }
        let unit = json!({"cortical_unit_index": 0, "frame_change_handling": "Absolute", "device_grouping": list});
        read(&json!({"output_units_and_decoder_properties": {"Muscle": [[unit, {}]]}}))
    };
    let import = read_with(&[json!(2), json!(0), json!(1)]);
    let numbers: Vec<_> = import.units[0]
        .unit
        .described_channels
        .iter()
        .map(|said| (said.channel, said.name.clone()))
        .collect();
    assert_eq!(numbers, [(2, text("0")), (0, text("1")), (1, text("2"))]);
    let refused = |numbers: &[Value]| read_with(numbers).refused[0].reason.to_string();
    for wrong in [json!(2), json!(-1), json!("first")] {
        let text = refused(&[wrong, Value::Null]);
        assert_eq!(text, "a channel number is not valid for this unit. Use a whole number from 0 to 1");
    }
    assert!(refused(&[json!(1)]).ends_with("It has only one channel, so use 0"));
    assert!(refused(&[json!(1), Value::Null]).starts_with("two channels have the number 1. Give each channel its own number."));
}

#[test]
fn what_cannot_be_used_is_left_out_and_the_rest_registers() {
    let same = json!({"value_at_0": 1.0, "value_at_1": 1.0, "unit": "rad"});
    let mut list = channels(3);
    list[0]["physical_range"] = json!("wide");
    list[1] = json!({"friendly_name": "Elbow", "device_properties": {"joint_name": "x".repeat(97), "actuator_name": "motor"}, "physical_range": same});
    list[2]["friendly_name"] = json!("two\nlines");
    let unit = json!({"cortical_unit_index": 4, "frame_change_handling": "Absolute", "friendly_name": "Arm", "device_grouping": list});
    let import = read(&json!({"output_units_and_decoder_properties": {"Muscle": [[unit, {}]]}}));
    assert_eq!(import.refused, []);
    let read = &import.units[0].unit;
    let elbow = AgentChannel {
        channel: 1,
        name: text("Elbow"),
        actuator: text("motor"),
        ..AgentChannel::default()
    };
    assert_eq!((read.name.as_deref(), &read.described_channels), (Some("Arm"), &vec![elbow]));
    let mut left_out: Vec<_> = import.left_out.iter().map(|left_out| (left_out.group, left_out.channel)).collect();
    left_out.sort_unstable();
    assert_eq!(left_out, [(4, Some(0)), (4, Some(1)), (4, Some(1)), (4, Some(2))]);
}

/// Each schema with its name in the JSON and its default depth
const POSE_SCHEMAS: [(PoseSchema, &str, u32); 8] = [
    (PoseSchema::HumanBody, "HumanBody", 17),
    (PoseSchema::HumanHand, "HumanHand", 21),
    (PoseSchema::HumanFace, "HumanFace", 68),
    (PoseSchema::Quadruped, "Quadruped", 20),
    (PoseSchema::Avian, "Avian", 14),
    (PoseSchema::Arthropod, "Arthropod", 18),
    (PoseSchema::Object6DoF, "Object6DoF", 9),
    (PoseSchema::Custom, "Custom", 17),
];

const POSE: Unit = Unit::Motor(MotorUnit::PoseEstimation);

/// What is read of a pose unit with this schema and these settings of its coder
fn read_pose(schema: Value, coder: Value) -> LegacyImport {
    let unit = json!({
        "cortical_unit_index": 0,
        "io_configuration_flags": {"frame_change_handling": "Absolute", "pose_schema": schema},
        "device_grouping": channels(1)
    });
    read(&json!({"output_units_and_decoder_properties": {"PoseEstimation": [[unit, coder]]}}))
}

#[test]
fn every_pose_schema_is_written_and_read_back() {
    for (schema, name, depth) in POSE_SCHEMAS {
        let asked = CorticalUnitSpawnRequest::new(POSE).with_pose_schema(schema);
        for asked in [asked, asked.with_channel_size(0, [32, 16, depth + 1]).unwrap()] {
            let written = serde_json::to_value(LegacyRegistration::from_units(&unnamed(&[asked]))).unwrap();
            let flags = &written["output_units_and_decoder_properties"]["PoseEstimation"][0][0]["io_configuration_flags"];
            assert_eq!(flags["pose_schema"], json!(name));
            let read = there_and_back(asked);
            assert_eq!(read.pose_schema(), Some(schema));
            assert!(read.check().unwrap().areas(0).eq(asked.check().unwrap().areas(0)), "{name}");
        }
    }
}

#[test]
fn a_pose_without_a_schema_stays_without_one() {
    let asked = CorticalUnitSpawnRequest::new(POSE);
    let written = serde_json::to_value(LegacyRegistration::from_units(&unnamed(&[asked]))).unwrap();
    let flags = &written["output_units_and_decoder_properties"]["PoseEstimation"][0][0]["io_configuration_flags"];
    assert_eq!(flags.get("pose_schema"), None);
    assert_eq!(there_and_back(asked).pose_schema(), None);
    let import = read_pose(Value::Null, json!({}));
    assert_eq!(import.units[0].unit.request.pose_schema(), None);
    assert_eq!(sizes(&import.units[0]), [[64, 64, 17]]);
}

#[test]
fn a_pose_without_dimensions_has_the_depth_of_its_schema() {
    for (schema, name, depth) in POSE_SCHEMAS {
        let import = read_pose(json!(name), json!({}));
        assert_eq!(import.refused, []);
        assert_eq!(import.units[0].unit.request.pose_schema(), Some(schema));
        assert_eq!(sizes(&import.units[0]), [[64, 64, depth]], "{name}");
    }
}

#[test]
fn a_pose_keeps_the_dimensions_it_says() {
    let coder = json!({"PoseEstimation": {"width": 32, "height": 16, "depth": 17}});
    let import = read_pose(json!("HumanHand"), coder);
    assert_eq!(sizes(&import.units[0]), [[32, 16, 17]]);
}

#[test]
fn a_pose_schema_that_does_not_exist_is_refused() {
    for schema in [json!("Fish"), json!("humanbody"), json!(""), json!(3)] {
        let import = read_pose(schema.clone(), json!({}));
        assert_eq!(import.units, [], "{schema}");
        assert_eq!(
            import.refused[0].reason,
            LegacyRefusal::PoseSchema,
            "{schema}"
        );
    }
}
