use core::num::NonZeroU16;
use crate::feagi_io_units::request::Axis;
use crate::feagi_io_units::{
    AllowedFrames, AreaCoding, CorticalUnitSpawnRequest, Frames, GivenName, GivenNameError, MotorUnit, PercentageLayout, Placement, PoseSchema,
    RequestError, SensorUnit, Unit, UnitArea, UnitAreaRole, ValueCount, MAX_DEPTH, MAX_GIVEN_NAME_BYTES,
};

const INFRARED: Unit = Unit::Sensor(SensorUnit::Infrared);

fn request(unit: Unit) -> CorticalUnitSpawnRequest {
    CorticalUnitSpawnRequest::new(unit)
}

fn sized(unit: Unit, area: u8, size: [u32; 3]) -> Result<crate::feagi_io_units::CheckedUnit, RequestError> {
    request(unit).with_channel_size(area, size)?.check()
}

#[test]
fn a_size_for_an_area_the_unit_does_not_have_is_refused() {
    let error = RequestError::NoSuchArea { area: 1, areas_of_unit: 1 };
    assert_eq!(request(INFRARED).with_channel_size(1, [1, 1, 1]).err(), Some(error));
    assert_eq!(
        request(INFRARED).with_channel_size(200, [1, 1, 1]).err(),
        Some(RequestError::NoSuchArea { area: 200, areas_of_unit: 1 })
    );
    // A request that came over the wire can carry one anyway: area 1 of Infrared, in the second slot
    let mut wire = vec![0u8, 0, 0, 1, 0, 0, 0, 0, 1, 1, 1, 1];
    // seven areas without a size, then no pose schema
    wire.extend([0u8; 8]);
    let read: CorticalUnitSpawnRequest = postcard::from_bytes(&wire).expect("reads");
    assert_eq!(read.check().err(), Some(error));
}

#[test]
fn only_two_columns_of_a_gaze_centre_go_deeper_than_its_table() {
    let gaze = Unit::Motor(MotorUnit::Gaze);
    for depth in [1, 2, MAX_DEPTH] {
        assert!(sized(gaze, 0, [2, 1, depth]).is_ok(), "{depth}");
    }
    let too_deep = |size, largest| {
        Some(RequestError::SizeAboveLimit {
            area: 0,
            axis: Axis::Z,
            size,
            largest,
        })
    };
    assert_eq!(sized(gaze, 0, [2, 1, MAX_DEPTH + 1]).err(), too_deep(MAX_DEPTH + 1, 1));
    for size in [[1, 1, 2], [3, 1, 2], [2, 2, 2], [8, 8, 2], [4, 1, 10]] {
        assert_eq!(sized(gaze, 0, size).err(), too_deep(size[2], 1), "{size:?}");
    }
    assert_eq!(
        sized(gaze, 0, [2, 1, 0]).err(),
        Some(RequestError::SizeBelowLimit {
            area: 0,
            axis: Axis::Z,
            size: 0,
            smallest: 1
        })
    );
    // Its other area, and other units, keep their limits
    assert!(sized(gaze, 1, [1, 1, MAX_DEPTH]).is_ok());
    assert!(sized(Unit::Motor(MotorUnit::ImageEnhancements), 0, [3, 1, MAX_DEPTH + 1]).is_err());
}

#[test]
fn frames_the_unit_does_not_take_are_refused() {
    for unit in [
        Unit::Sensor(SensorUnit::CountInput),
        Unit::Sensor(SensorUnit::CartesianPosition),
        Unit::Motor(MotorUnit::Muscle),
    ] {
        let error = request(unit).with_frames(Frames::Incremental).check().err();
        assert_eq!(error, Some(RequestError::FramesNotAllowed { frames: Frames::Incremental }), "{unit:?}");
        assert!(request(unit).check().is_ok());
    }
    assert!(request(INFRARED).with_frames(Frames::Incremental).check().is_ok());
}

#[test]
fn each_limit_is_checked_on_each_axis_with_its_value() {
    // Infrared: smallest 1 x 1 x 1, largest 1 x 1 x 1024
    assert!(sized(INFRARED, 0, [1, 1, 1]).is_ok());
    assert!(sized(INFRARED, 0, [1, 1, 1024]).is_ok());
    assert_eq!(
        sized(INFRARED, 0, [0, 1, 5]).err(),
        Some(RequestError::SizeBelowLimit {
            area: 0,
            axis: Axis::X,
            size: 0,
            smallest: 1
        })
    );
    assert_eq!(
        sized(INFRARED, 0, [1, 0, 5]).err(),
        Some(RequestError::SizeBelowLimit {
            area: 0,
            axis: Axis::Y,
            size: 0,
            smallest: 1
        })
    );
    assert_eq!(
        sized(INFRARED, 0, [1, 1, 0]).err(),
        Some(RequestError::SizeBelowLimit {
            area: 0,
            axis: Axis::Z,
            size: 0,
            smallest: 1
        })
    );
    assert_eq!(
        sized(INFRARED, 0, [2, 1, 5]).err(),
        Some(RequestError::SizeAboveLimit {
            area: 0,
            axis: Axis::X,
            size: 2,
            largest: 1
        })
    );
    assert_eq!(
        sized(INFRARED, 0, [1, 2, 5]).err(),
        Some(RequestError::SizeAboveLimit {
            area: 0,
            axis: Axis::Y,
            size: 2,
            largest: 1
        })
    );
    assert_eq!(
        sized(INFRARED, 0, [1, 1, 1025]).err(),
        Some(RequestError::SizeAboveLimit {
            area: 0,
            axis: Axis::Z,
            size: 1025,
            largest: 1024
        })
    );
    // A limit of a later area names that area. Raw IMU is 6 wide in all three
    let imu = Unit::Sensor(SensorUnit::RawImu);
    assert_eq!(
        sized(imu, 2, [5, 1, 10]).err(),
        Some(RequestError::SizeBelowLimit {
            area: 2,
            axis: Axis::X,
            size: 5,
            smallest: 6
        })
    );
}

#[test]
fn a_width_no_form_has_is_refused() {
    let spatial = Unit::Motor(MotorUnit::SpatialPointer);
    for width in [1, 3] {
        assert!(sized(spatial, 0, [width, 1, 10]).is_ok(), "absolute width {width}");
    }
    assert_eq!(
        sized(spatial, 0, [2, 1, 10]).err(),
        Some(RequestError::NoVariantWidth {
            area: 0,
            frames: Frames::Absolute,
            width: 2
        })
    );
    assert_eq!(
        request(spatial)
            .with_frames(Frames::Incremental)
            .with_channel_size(0, [3, 1, 10])
            .and_then(|r| r.check())
            .err(),
        Some(RequestError::NoVariantWidth {
            area: 0,
            frames: Frames::Incremental,
            width: 3
        })
    );
    let enhancements = Unit::Motor(MotorUnit::ImageEnhancements);
    assert!(sized(enhancements, 0, [3, 1, 10]).is_ok());
    assert_eq!(
        sized(enhancements, 0, [6, 1, 10]).err(),
        Some(RequestError::NoVariantWidth {
            area: 0,
            frames: Frames::Absolute,
            width: 6
        })
    );
}

#[test]
fn the_width_of_a_form_is_the_default_for_its_frames() {
    let spatial = request(Unit::Motor(MotorUnit::SpatialPointer));
    let absolute = spatial.check().expect("defaults pass");
    let incremental = spatial.with_frames(Frames::Incremental).check().expect("defaults pass");
    let sizes = |checked: crate::feagi_io_units::CheckedUnit| checked.areas(0).map(|area| (area.size()[0], area.name().to_string())).collect::<Vec<_>>();
    assert_eq!(sizes(absolute), [(3, "Spatial Pointer Absolute".to_string())]);
    assert_eq!(sizes(incremental), [(6, "Spatial Pointer Incremental".to_string())]);
}

#[test]
fn too_many_voxels_is_an_error_and_not_an_overflow() {
    let vision = Unit::Sensor(SensorUnit::SimpleVision);
    let largest = [4096, 4096, 3];
    assert!(sized(vision, 0, largest).is_ok());
    let channels = NonZeroU16::new(u16::MAX).expect("not 0");
    let error = request(vision)
        .with_channels(channels)
        .with_channel_size(0, largest)
        .and_then(|r| r.check())
        .err();
    assert_eq!(
        error,
        Some(RequestError::TooManyVoxels {
            area: 0,
            channels: u16::MAX,
            size: largest
        })
    );
    // The edge: 4096 x 4096 x 3 x 85 fits, x 86 does not
    let edge = |n: u16| {
        request(vision)
            .with_channels(NonZeroU16::new(n).expect("not 0"))
            .with_channel_size(0, largest)
            .and_then(|r| r.check())
    };
    assert!(edge(85).is_ok());
    assert!(edge(86).is_err());
    // Many channels of a small area are fine
    assert!(request(INFRARED).with_channels(channels).check().is_ok());
    // The size of the whole area is worked out without overflow as well
    let areas: Vec<_> = edge(85).expect("fits").areas(0).collect();
    assert_eq!(areas[0].size(), [4096 * 85, 4096, 3]);
}

#[test]
fn only_sensors_can_hold_the_last_frame() {
    assert_eq!(
        request(Unit::Motor(MotorUnit::Gaze)).with_hold_last_frame(false).check().err(),
        Some(RequestError::HoldLastFrameOnMotor)
    );
    let holding = |hold: Option<bool>| {
        let base = request(INFRARED);
        let checked = match hold {
            Some(hold) => base.with_hold_last_frame(hold).check(),
            None => base.check(),
        }
        .expect("passes");
        checked.areas(0).map(|area| area.unit_area().hold_last_frame()).collect::<Vec<_>>()
    };
    assert_eq!(holding(None), [true]);
    assert_eq!(holding(Some(false)), [false]);
    assert_eq!(holding(Some(true)), [true]);
}

#[test]
fn every_unit_with_defaults_passes_and_gives_its_areas() {
    let all = crate::feagi_io_units::SensorUnit::ALL
        .iter()
        .map(|u| Unit::Sensor(*u))
        .chain(MotorUnit::ALL.iter().map(|u| Unit::Motor(*u)));
    for unit in all {
        let definition = unit.definition();
        for frames in [Frames::Absolute, Frames::Incremental] {
            for placement in [Placement::Linear, Placement::Fractional] {
                let result = request(unit).with_frames(frames).with_placement(placement).check();
                if frames == Frames::Incremental && definition.frames == AllowedFrames::AbsoluteOnly {
                    assert!(result.is_err());
                    continue;
                }
                if placement == Placement::Fractional && matches!(unit, Unit::Sensor(SensorUnit::Force) | Unit::Motor(MotorUnit::RotaryMotor)) {
                    assert_eq!(
                        result.err(),
                        Some(RequestError::TooNarrow {
                            area: 0,
                            width: 1,
                            needed: 2
                        }),
                        "{unit:?} {frames:?}"
                    );
                    continue;
                }
                let checked = result.unwrap_or_else(|error| panic!("{unit:?} {frames:?}: {error}"));
                let areas: Vec<_> = checked.areas(0).collect();
                assert_eq!(areas.len(), definition.areas.len(), "{unit:?}");
                for (index, area) in areas.iter().enumerate() {
                    assert_eq!(area.unit_area().area() as usize, index);
                    assert_eq!(area.unit_area().unit(), unit);
                    assert_eq!(area.firing_threshold(), definition.firing_threshold);
                    assert!(!area.name().to_string().is_empty());
                    assert!(area.size().iter().all(|side| *side >= 1));
                }
            }
        }
    }
}

#[test]
fn a_sensor_of_changes_never_holds() {
    let checked = request(Unit::Sensor(SensorUnit::RawImu))
        .with_frames(Frames::Incremental)
        .with_hold_last_frame(true)
        .check()
        .expect("passes");
    assert!(checked.areas(0).all(|area| !area.unit_area().hold_last_frame()));
    // As a genome file can say it
    let area = checked.areas(0).next().expect("an area").unit_area();
    let role = UnitAreaRole::Sensor { unit: SensorUnit::RawImu, hold_last_frame: true };
    let loaded = UnitArea::new(role, area.area(), area.group(), area.channels(), area.coding()).expect("an area");
    assert!(!loaded.hold_last_frame());
}

#[test]
fn a_new_area_carries_what_the_request_said() {
    let channels = NonZeroU16::new(4).expect("not 0");
    let checked = request(Unit::Sensor(SensorUnit::RawImu))
        .with_group(258)
        .with_channels(channels)
        .with_frames(Frames::Incremental)
        .with_placement(Placement::Fractional)
        .check()
        .expect("passes");
    assert_eq!(checked.unit(), Unit::Sensor(SensorUnit::RawImu));
    assert_eq!(checked.group(), 258);
    let areas: Vec<_> = checked.areas(7).collect();
    let second = &areas[1];
    assert_eq!(second.name().to_string(), "Raw IMU-258-1");
    assert_eq!(second.size(), [24, 1, 10]);
    assert_eq!(second.unit_area().channels(), Some(channels));
    assert_eq!(second.unit_area().group(), 258);
    assert_eq!(
        second.unit_area().role(),
        UnitAreaRole::Sensor {
            unit: SensorUnit::RawImu,
            // A sensor of changes never holds
            hold_last_frame: false
        }
    );
    assert!(matches!(
        second.unit_area().coding(),
        AreaCoding::Percentage {
            signed: true,
            frames: Frames::Incremental,
            placement: Placement::Fractional,
            ..
        }
    ));
    // Row 7 of a unit 10 high is 70 below row 0 on Y, and the areas chain in X with a gap of 10
    assert_eq!(areas[0].position(), [70, 140, -10]);
    assert_eq!(second.position(), [70 + 24 + 10, 140, -10]);
}

#[test]
fn two_areas_of_one_unit_with_one_coding_take_different_places() {
    let checked = request(Unit::Sensor(SensorUnit::RawImu)).check().expect("passes");
    let areas: Vec<_> = checked.areas(0).collect();
    assert!(!areas[0].unit_area().occupies_same_place(&areas[1].unit_area()));
    assert!(areas[0].unit_area().occupies_same_place(&areas[0].unit_area()));
}

#[test]
fn errors_say_something() {
    use std::string::ToString;
    let errors = [
        RequestError::NoSuchArea { area: 1, areas_of_unit: 1 },
        RequestError::FramesNotAllowed { frames: Frames::Incremental },
        RequestError::SizeBelowLimit {
            area: 0,
            axis: Axis::X,
            size: 0,
            smallest: 1,
        },
        RequestError::SizeAboveLimit {
            area: 0,
            axis: Axis::Z,
            size: 9,
            largest: 8,
        },
        RequestError::NoVariantWidth {
            area: 0,
            frames: Frames::Absolute,
            width: 2,
        },
        RequestError::TooManyVoxels {
            area: 0,
            channels: 9,
            size: [1, 1, 1],
        },
        RequestError::TooNarrow {
            area: 0,
            width: 1,
            needed: 2,
        },
        RequestError::HoldLastFrameOnMotor,
    ];
    for error in errors {
        assert!(!error.to_string().is_empty());
    }
}

#[test]
fn a_signed_single_value_in_fractional_placement_does_not_fit_its_area() {
    // Its coder writes two columns per channel (plus, then minus) and the table gives one
    for unit in [Unit::Sensor(SensorUnit::Force), Unit::Motor(MotorUnit::RotaryMotor)] {
        for frames in [Frames::Absolute, Frames::Incremental] {
            let fractional = request(unit).with_frames(frames).with_placement(Placement::Fractional);
            assert_eq!(
                fractional.check().err(),
                Some(RequestError::TooNarrow {
                    area: 0,
                    width: 1,
                    needed: 2
                }),
                "{unit:?} {frames:?}"
            );
            // More channels are no better: each is one column wide and the coder needs two
            let more = fractional.with_channels(NonZeroU16::new(5).expect("not 0"));
            assert_eq!(
                more.check().err(),
                Some(RequestError::TooNarrow {
                    area: 0,
                    width: 1,
                    needed: 2
                }),
                "{unit:?} {frames:?}"
            );
            // Linear placement keeps the sign along the depth, in one column
            assert!(request(unit).with_frames(frames).check().is_ok(), "{unit:?} {frames:?}");
        }
    }
    // A wider area is allowed: Analog GPIO is 8 wide and its coder uses one column
    assert!(sized(Unit::Sensor(SensorUnit::AnalogGpio), 0, [8, 8, 1]).is_ok());
    assert!(request(Unit::Sensor(SensorUnit::AnalogGpio))
        .with_placement(Placement::Fractional)
        .check()
        .is_ok());
}

#[test]
fn what_the_old_encoder_does_with_the_combination() {
    // The old core writes this combination with two channels in an area two columns wide (one
    // per channel). Channel 0 puts its plus column at X 0 and its minus column at X 1, which is
    // where channel 1 would be. Channel 1 puts its columns at X 2 and X 3: outside the area.
    let layout = PercentageLayout::new(NonZeroU16::new(2).expect("not 0"), ValueCount::One, true, Placement::Fractional, 20).expect("layout");
    let columns = |channel: u16, value: f32| {
        let mut out = Vec::new();
        layout
            .encode(channel, &[value], |voxel| {
                out.push(voxel.xyz()[0]);
                Ok(())
            })
            .expect("encodes");
        out
    };
    let area_width = 2;
    assert_eq!((columns(0, 0.5), columns(0, -0.5)), (vec![0], vec![1]));
    assert_eq!((columns(1, 0.5), columns(1, -0.5)), (vec![2], vec![3]));
    assert!(columns(1, 0.5).iter().chain(&columns(1, -0.5)).all(|x| *x >= area_width));
}

#[test]
fn a_given_name_that_shows_nothing_or_does_not_fit_is_refused() {
    let error = |name: &str| GivenName::new(name).unwrap_err();
    assert_eq!([error(""), error("  "), error("\u{200B}")], [GivenNameError::Empty; 3]);
    assert_eq!([error("a\nb"), error("a\tb"), error("a\u{2028}b")], [GivenNameError::NotShown; 3]);
    assert_eq!(error(&"é".repeat(49)), GivenNameError::TooLong);
    assert_eq!(GivenName::new(&"é".repeat(48)).unwrap().as_str().len(), MAX_GIVEN_NAME_BYTES);
}

const SCHEMAS: [(PoseSchema, u32); 8] = [
    (PoseSchema::HumanBody, 17),
    (PoseSchema::HumanHand, 21),
    (PoseSchema::HumanFace, 68),
    (PoseSchema::Quadruped, 20),
    (PoseSchema::Avian, 14),
    (PoseSchema::Arthropod, 18),
    (PoseSchema::Object6DoF, 9),
    (PoseSchema::Custom, 17),
];

const POSE: Unit = Unit::Motor(MotorUnit::PoseEstimation);

fn pose_area(request: CorticalUnitSpawnRequest) -> ([u32; 3], AreaCoding) {
    let checked = request.check().expect("passes");
    let area = checked.areas(0).next().expect("one area");
    (area.size(), area.unit_area().coding())
}

fn pose_of(schema: PoseSchema) -> AreaCoding {
    AreaCoding::Pose {
        frames: Frames::Absolute,
        schema,
    }
}

#[test]
fn every_pose_schema_survives_the_wire_and_reaches_its_area() {
    for (schema, depth) in SCHEMAS {
        let sent = request(POSE).with_pose_schema(schema);
        let mut buffer = [0; 64];
        let bytes = postcard::to_slice(&sent, &mut buffer).expect("fits");
        let read: CorticalUnitSpawnRequest = postcard::from_bytes(bytes).expect("reads");
        assert_eq!(read.pose_schema(), Some(schema));
        assert_eq!(pose_area(read), ([64, 64, depth], pose_of(schema)), "{schema:?}");
    }
}

#[test]
fn a_size_given_for_a_pose_area_is_kept_whatever_the_schema() {
    for (schema, _) in SCHEMAS {
        for size in [[1, 1, 1], [40, 30, 17], [64, 64, 256]] {
            let asked = request(POSE).with_pose_schema(schema).with_channel_size(0, size).expect("area 0");
            assert_eq!(pose_area(asked), (size, pose_of(schema)));
        }
    }
}

#[test]
fn an_unstated_schema_is_a_human_body_and_not_custom() {
    let unstated = request(POSE);
    assert_eq!(unstated.pose_schema(), None);
    assert_eq!(pose_area(unstated), ([64, 64, 17], pose_of(PoseSchema::HumanBody)));
    let custom = request(POSE).with_pose_schema(PoseSchema::Custom);
    assert_eq!(pose_area(custom), ([64, 64, 17], pose_of(PoseSchema::Custom)));
    assert_ne!(custom, request(POSE).with_pose_schema(PoseSchema::HumanBody));
}

#[test]
fn only_a_pose_unit_takes_a_pose_schema() {
    let sensors = SensorUnit::ALL.iter().copied().map(Unit::Sensor);
    let motors = MotorUnit::ALL.iter().copied().map(Unit::Motor);
    for unit in sensors.chain(motors).filter(|unit| *unit != POSE) {
        for (schema, _) in SCHEMAS {
            let asked = request(unit).with_pose_schema(schema);
            assert_eq!(asked.check().err(), Some(RequestError::PoseSchemaNotAllowed), "{unit:?}");
        }
    }
}
