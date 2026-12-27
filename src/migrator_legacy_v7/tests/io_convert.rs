//! Sensor and motor areas in the 7 to 8 step, on small made up genomes.
#![cfg(feature = "legacy-genomes")]

use super::genome_file_support;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::leak_regulation::LeakRegulationSettings;
use crate::feagi_connectome::connectome_basis::neuron_models::neuron_models::feagi_legacy::quantizations::quant_standard_32_bit::NMFeagiLegacyQuantStandard32Bit;
use crate::feagi_genome::data::genomes::storage::GenomeStorageLiteOrFull;
use crate::feagi_io_units::{AreaCoding, Frames, MotorUnit, Placement, SensorUnit, Unit, UnitArea, UnitAreaRole, ValueCount};
use crate::migrator_legacy_v7::constants::*;
use crate::migrator_legacy_v7::input::{GenomeV7, OriginalHeader};
use crate::migrator_legacy_v7::report::{AreaEntry, ChainSummary};
use crate::migrator_legacy_v7::skip_reason::SkipReason;
use crate::migrator_legacy_v7::{Migrated, migrate_to_feagi_v8_lite_or_full};
use serde_json::{Value, json};

//region Helpers

/// An id in the old core's last layout
fn today_id(direction: u8, code: &[u8; 3], coding: u8, area: u8, group: u16) -> String {
    let [group_low, group_high] = group.to_le_bytes();
    STANDARD.encode([direction, code[0], code[1], code[2], coding | (area << 4), 0, group_low, group_high])
}

/// An id in the earlier layout
fn earlier_id(direction: u8, code: &[u8; 3], coding: u8, area: u8, group: u8) -> String {
    STANDARD.encode([direction, code[0], code[1], code[2], coding, 0, area, group])
}

fn custom_id() -> String {
    STANDARD.encode([b'c', 1, 1, 2, 3, 4, 5, 6])
}

fn area(name: &str) -> Value {
    json!({
        "cortical_name": name,
        "block_boundaries": [2, 1, 1],
        "per_voxel_neuron_cnt": 1,
        "relative_coordinate": [1, 2, 3],
        "2d_coordinate": [4, 5],
        "refractory_period": 0,
        "firing_threshold": 1.0,
        "leak_coefficient": 0.0,
        "neuron_excitability": 1.0,
        "postsynaptic_current": 1.0,
        "cortical_mapping_dst": {}
    })
}

fn connect(area: &mut Value, destination: &str) {
    area["cortical_mapping_dst"][destination] =
        json!([{"morphology_id": "m", "postSynapticCurrent_multiplier": 1.0, "synaptic_delay_bursts": 1, "plasticity_flag": false}]);
}

fn run(areas: Vec<(String, Value)>, regions: Value) -> Migrated {
    let blueprint: serde_json::Map<String, Value> = areas.into_iter().collect();
    let document = json!({
        "genome_id": "test genome",
        "genome_title": "Test",
        "genome_schema_version": 7,
        "blueprint": blueprint,
        "brain_regions": regions,
        "neuron_morphologies": {"m": {"type": "patterns", "class": "custom", "parameters": {"patterns": [[["*", "*", "*"], ["*", "*", "*"]]]}}},
        "physiology": {"simulation_timestep": 0.05}
    });
    let genome: GenomeV7 = serde_json::from_value(document).expect("the made up genome has the version 7 shape");
    let chain = ChainSummary {
        from_version: 7,
        to_version: 7,
        migrators_applied: Vec::new(),
        normalizers_applied: Vec::new(),
        advisory_warnings: Vec::new(),
        blocking_errors: Vec::new(),
    };
    migrate_to_feagi_v8_lite_or_full(&genome, &OriginalHeader::default(), chain).expect("the step converts")
}

fn entry<'a>(migrated: &'a Migrated, name: &str) -> &'a AreaEntry {
    migrated
        .report
        .areas
        .iter()
        .find(|entry| entry.name == name)
        .expect("the area is in the report")
}

fn unit_area(migrated: &Migrated, name: &str) -> UnitArea {
    let area = migrated.areas.iter().find(|area| area.name == name).expect("the area converts");
    area.settings.unit_area.expect("the area belongs to a unit")
}

/// The one sensor area `name` with these keys added
fn one_sensor(code: &[u8; 3], settings: &[(&str, Value)]) -> Migrated {
    let mut one = area("S");
    for (key, value) in settings {
        one[*key] = value.clone();
    }
    run(vec![(today_id(b'i', code, 0, 0, 0), one)], json!({}))
}

/// The unit areas the built genome holds
fn built_unit_areas(migrated: &Migrated) -> Vec<UnitArea> {
    let GenomeStorageLiteOrFull::Lite(built) = &migrated.genome else {
        panic!("lite")
    };
    built.get_cortical_areas().values().filter_map(|area| area.get_unit_area()).collect()
}

//endregion

//region The other keys of an old area

#[test]
fn dev_count_is_the_number_of_channels() {
    let migrated = one_sensor(b"inf", &[("dev_count", json!(7))]);
    assert_eq!(unit_area(&migrated, "S").channels().map(|channels| channels.get()), Some(7));
    assert_eq!(built_unit_areas(&migrated), vec![unit_area(&migrated, "S")]);
}

#[test]
fn without_a_usable_dev_count_the_channels_are_not_known() {
    let migrated = one_sensor(b"inf", &[]);
    assert_eq!(unit_area(&migrated, "S").channels(), None);
    assert!(!entry(&migrated, "S").notes.iter().any(|note| note == NOTE_IO_NO_CHANNELS));
    for count in [json!(0), json!(70000), json!("three")] {
        let migrated = one_sensor(b"inf", &[("dev_count", count.clone())]);
        assert_eq!(unit_area(&migrated, "S").channels(), None, "{count}");
        assert!(entry(&migrated, "S").notes.iter().any(|note| note == NOTE_IO_NO_CHANNELS), "{count}");
    }
}

#[test]
fn hold_last_frame_is_taken_from_the_genome_or_from_the_unit() {
    let default = SensorUnit::Infrared.definition().holds_last_frame;
    assert_eq!(unit_area(&one_sensor(b"inf", &[]), "S").hold_last_frame(), default);
    for hold in [true, false] {
        let migrated = one_sensor(b"inf", &[("sensory_hold_last_frame", json!(hold))]);
        assert_eq!(unit_area(&migrated, "S").hold_last_frame(), hold);
    }
}

#[test]
fn an_io_plate_id_is_not_converted_and_is_named() {
    let migrated = one_sensor(b"inf", &[("io_plate_id", json!("plate"))]);
    assert!(entry(&migrated, "S").converted);
    assert!(migrated.report.ignored_keys.iter().any(|key| key.key == "io_plate_id"));
}

#[test]
fn the_sensor_and_motor_keys_of_another_area_are_named() {
    let mut one = area("C");
    one["dev_count"] = json!(3);
    one["sensory_hold_last_frame"] = json!(true);
    let migrated = run(vec![(custom_id(), one)], json!({}));
    let named: Vec<&str> = migrated.report.ignored_keys.iter().map(|key| key.key.as_str()).collect();
    assert!(named.contains(&"dev_count") && named.contains(&"sensory_hold_last_frame"), "{named:?}");
}

//endregion

//region Ids

#[test]
fn todays_ids_give_unit_area_group_and_coding() {
    let migrated = run(
        vec![
            (today_id(b'i', b"svi", 9, 4, 2), area("vision")),
            (today_id(b'o', b"mot", 5, 0, 1), area("motor")),
        ],
        json!({}),
    );
    let vision = unit_area(&migrated, "vision");
    assert_eq!(vision.unit(), Unit::Sensor(SensorUnit::SegmentedVision));
    assert_eq!((vision.area(), vision.group()), (4, 2));
    assert_eq!(vision.coding(), AreaCoding::Picture { frames: Frames::Absolute });
    let motor = unit_area(&migrated, "motor");
    assert_eq!(
        motor.role(),
        UnitAreaRole::Motor {
            unit: MotorUnit::RotaryMotor
        }
    );
    assert_eq!((motor.area(), motor.group()), (0, 1));
    let coding = AreaCoding::Percentage {
        values: ValueCount::One,
        signed: true,
        frames: Frames::Absolute,
        placement: Placement::Linear,
    };
    assert_eq!(motor.coding(), coding);
    assert!(migrated.report.notes.iter().any(|note| note == NOTE_IO_LAYOUT_TODAY));
}

#[test]
fn ids_of_the_earlier_layout_are_repaired() {
    let migrated = run(
        vec![
            (earlier_id(b'i', b"inf", 1, 0, 1), area("sensor")),
            (earlier_id(b'o', b"mot", 5, 0, 2), area("motor")),
        ],
        json!({}),
    );
    assert_eq!((unit_area(&migrated, "sensor").area(), unit_area(&migrated, "sensor").group()), (0, 1));
    assert_eq!((unit_area(&migrated, "motor").area(), unit_area(&migrated, "motor").group()), (0, 2));
    assert!(migrated.report.notes.iter().any(|note| note == NOTE_IO_LAYOUT_EARLIER));
}

#[test]
fn an_unknown_code_skips_that_area_only() {
    let migrated = run(
        vec![
            (today_id(b'i', b"zzz", 0, 0, 0), area("unknown unit")),
            (today_id(b'i', b"inf", 15, 0, 0), area("unknown coding")),
            (today_id(b'i', b"inf", 0, 0, 0), area("kept")),
        ],
        json!({}),
    );
    assert_eq!(entry(&migrated, "unknown unit").skip_reason, Some(SkipReason::AreaIoUnit));
    assert_eq!(entry(&migrated, "unknown coding").skip_reason, Some(SkipReason::AreaIoCoding));
    assert!(entry(&migrated, "kept").converted);
    assert_eq!(migrated.report.counts.areas_converted, 1);
}

//endregion

//region Regions

#[test]
fn sensor_and_motor_areas_keep_their_region_the_root_included() {
    let inner = "01a275eb-3362-77b9-9a49-f21e368e2c19";
    let (rooted, nested, nowhere) = (
        today_id(b'i', b"inf", 0, 0, 0),
        today_id(b'o', b"mot", 0, 0, 0),
        today_id(b'i', b"inf", 0, 0, 1),
    );
    let regions = json!({
        "root-region": {"region_id": "root-region", "name": "Root", "cortical_areas": [rooted], "properties": {}},
        inner: {"region_id": inner, "name": "Inner", "cortical_areas": [nested], "properties": {"parent_region_id": "root-region"}}
    });
    let migrated = run(
        vec![(rooted, area("rooted")), (nested, area("nested")), (nowhere, area("nowhere"))],
        regions,
    );
    assert!(migrated.report.areas.iter().all(|entry| entry.converted));
    assert!(entry(&migrated, "nowhere").notes.iter().any(|note| note == NOTE_IO_IN_NO_REGION));
    assert!(!entry(&migrated, "rooted").notes.iter().any(|note| note == NOTE_IO_IN_NO_REGION));
    // Neither area in the root needs the added region
    assert!(!migrated.report.regions.iter().any(|region| region.role == "added"));
}

//endregion

//region Leak, connections, files

#[test]
fn a_sensor_and_a_motor_carry_their_leak() {
    let migrated = run(
        vec![
            (today_id(b'i', b"inf", 0, 0, 0), {
                let mut one = area("sensor");
                one["neuron_constant_leak"] = json!(0.5);
                one
            }),
            (today_id(b'o', b"mot", 0, 0, 0), {
                let mut one = area("motor");
                one["neuron_constant_leak"] = json!(0.25);
                one
            }),
        ],
        json!({}),
    );
    let GenomeStorageLiteOrFull::Lite(built) = &migrated.genome else {
        panic!("lite")
    };
    let mut leaks: Vec<f32> = built
        .get_cortical_areas()
        .values()
        .filter_map(|area| area.get_leak())
        .map(|leak: LeakRegulationSettings<NMFeagiLegacyQuantStandard32Bit>| leak.constant_leak)
        .collect();
    leaks.sort_by(f32::total_cmp);
    assert_eq!(leaks, vec![0.25, 0.5]);
}

fn sensor_middle_motor() -> Migrated {
    let (sensor, motor) = (today_id(b'i', b"inf", 0, 0, 0), today_id(b'o', b"mot", 0, 0, 0));
    let mut first = area("sensor");
    connect(&mut first, &custom_id());
    let mut middle = area("middle");
    connect(&mut middle, &motor);
    connect(&mut middle, &sensor);
    let mut last = area("motor");
    connect(&mut last, &custom_id());
    run(vec![(sensor, first), (custom_id(), middle), (motor, last)], json!({}))
}

#[test]
fn connections_to_and_from_sensors_and_motors_convert() {
    let migrated = sensor_middle_motor();
    assert_eq!(migrated.report.connections.len(), 4);
    assert!(migrated.report.connections.iter().all(|connection| connection.converted));
    assert!(migrated.report.connections.iter().all(|connection| connection.pairs == Some(4)));
}

#[test]
fn sensor_and_motor_areas_survive_save_and_load() {
    let migrated = sensor_middle_motor();
    assert_eq!(built_unit_areas(&migrated).len(), 2);
    let first = migrated.genome.to_file_bytes().expect("save");
    let loaded = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&first).expect("load");
    genome_file_support::assert_same_genome(&migrated.genome, &loaded);
    assert!(loaded.to_file_bytes().expect("save again") == first);
    let again = sensor_middle_motor();
    assert_eq!(again.report.digest, migrated.report.digest);
}

#[test]
fn what_a_unit_area_is_for_is_part_of_the_digest() {
    let none = one_sensor(b"inf", &[]);
    let three = one_sensor(b"inf", &[("dev_count", json!(3))]);
    assert_ne!(none.report.digest, three.report.digest);
}

//endregion
