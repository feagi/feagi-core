//! Modulators: one test per rule of how an old one becomes a new one, how lists are read, and a converted genome that saves, loads and saves
//! to the same bytes.
#![cfg(feature = "legacy-genomes")]

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use crate::feagi_connectome::connectome_basis::modulation::{ModulatorKind, ModulatorStrength, ModulatorTiming};
use crate::feagi_genome::basis::cortical_area::CorticalSubType;
use crate::feagi_genome::basis::cortical_area::processing::modulator_driver::CSTProcessingModulatorDriver;
use crate::feagi_genome::data::containers::modulator::ModulatorContainer;
use crate::feagi_genome::data::genomes::storage::{GenomeStorageLite, GenomeStorageLiteOrFull};
use crate::migrator_legacy_v7::constants::*;
use crate::migrator_legacy_v7::input::{GenomeV7, OriginalHeader};
use crate::migrator_legacy_v7::report::{AreaEntry, ChainSummary, ConnectionEntry, ModulatorEntry};
use crate::migrator_legacy_v7::skip_reason::SkipReason;
use crate::migrator_legacy_v7::{Migrated, migrate_to_feagi_v8_lite_or_full};
use serde_json::{Value, json};

//region Helpers

fn old_id(kind: u8, tag: u8) -> String {
    STANDARD.encode([kind, tag, 1, 2, 3, 4, 5, 6])
}

/// Ordinary areas are `c`, memory areas `m`, and the drivers that modulators made `g`
fn custom(tag: u8) -> String {
    old_id(b'c', tag)
}

fn driver(tag: u8) -> String {
    old_id(b'g', tag)
}

fn area(name: &str) -> Value {
    json!({
        "cortical_name": name, "block_boundaries": [1, 1, 1], "per_voxel_neuron_cnt": 1, "relative_coordinate": [1, 2, 3], "2d_coordinate": [4, 5],
        "refractory_period": 0, "firing_threshold": 1.0, "leak_coefficient": 0.0, "neuron_excitability": 1.0, "postsynaptic_current": 1.0,
        "postsynaptic_current_max": 30.0, "consecutive_fire_cnt_max": 0, "snooze_length": 0, "cortical_mapping_dst": {}
    })
}

/// A driver as the old core made it: a fire limit for the duration, a snooze period for the rest, and a spike train
fn driver_area(limit: u64, rest: u64) -> Value {
    let mut driver = area("Driver");
    (driver["consecutive_fire_cnt_max"], driver["snooze_length"], driver["spike_train"]) = (json!(limit), json!(rest), json!(true));
    driver
}

fn modulator(kind: &str, percent: f64, driver: &str) -> Value {
    json!({
        "type": kind, "magnitude_percent": percent, "effect_duration_bursts": 1, "rest_bursts": 0, "graded": false, "driver_cortical_id": driver
    })
}

fn with(mut value: Value, changes: &[(&str, Value)]) -> Value {
    for (key, change) in changes {
        value[*key] = change.clone();
    }
    value
}

fn rule(modulators: &[&str]) -> Value {
    json!({
        "morphology_id": "m", "postSynapticCurrent_multiplier": 1.0, "synaptic_delay_bursts": 1, "plasticity_flag": false, "modulators": modulators
    })
}

fn learning(modulators: &[&str]) -> Value {
    with(
        rule(modulators),
        &[
            ("plasticity_flag", json!(true)),
            ("plasticity_window", json!(4)),
            ("plasticity_constant", json!(2)),
            ("ltp_multiplier", json!(3)),
            ("ltd_multiplier", json!(1)),
        ],
    )
}

fn learned(modulators: &[&str]) -> Value {
    with(learning(modulators), &[("morphology_id", json!("associative_memory"))])
}

const A: u8 = 1;
const B: u8 = 2;
const C: u8 = 3;

#[derive(Default)]
struct Old {
    areas: Vec<(String, Value)>,
    modulators: Vec<(&'static str, Value)>,
    classifiers: Option<Value>,
}

impl Old {
    /// The areas A, B and C, and what is added
    fn new() -> Self {
        Old {
            areas: vec![(custom(A), area("A")), (custom(B), area("B")), (custom(C), area("C"))],
            ..Default::default()
        }
    }

    fn area(mut self, id: String, area: Value) -> Self {
        self.areas.push((id, area));
        self
    }

    fn modulator(mut self, name: &'static str, modulator: Value) -> Self {
        self.modulators.push((name, modulator));
        self
    }

    fn change(mut self, id: &str, key: &str, value: Value) -> Self {
        self.areas.iter_mut().find(|(known, _)| known == id).expect("an area").1[key] = value;
        self
    }

    fn connect(mut self, from: &str, to: &str, connection: Value) -> Self {
        let list = &mut self.areas.iter_mut().find(|(known, _)| known == from).expect("an area").1["cortical_mapping_dst"][to];
        if list.is_null() {
            *list = json!([]);
        }
        list.as_array_mut().expect("a list").push(connection);
        self
    }

    fn convert(self) -> Converted {
        let blueprint: serde_json::Map<String, Value> = self.areas.into_iter().collect();
        let modulators: serde_json::Map<String, Value> = self
            .modulators
            .into_iter()
            .map(|(name, modulator)| (name.to_string(), modulator))
            .collect();
        let all = json!({"type": "patterns", "class": "custom", "parameters": {"patterns": [[["*", "*", "*"], ["*", "*", "*"]]]}});
        let genome: GenomeV7 = serde_json::from_value(json!({
            "genome_id": "test genome", "genome_title": "Test", "genome_schema_version": 7, "blueprint": blueprint, "modulators": modulators,
            "classifiers": self.classifiers.unwrap_or(json!({})), "brain_regions": {}, "neuron_morphologies": {"m": all},
            "physiology": {"simulation_timestep": 0.05}
        }))
        .expect("the made up genome has the version 7 shape");
        let chain = ChainSummary {
            from_version: 7,
            to_version: 7,
            migrators_applied: Vec::new(),
            normalizers_applied: Vec::new(),
            advisory_warnings: Vec::new(),
            blocking_errors: Vec::new(),
        };
        Converted(migrate_to_feagi_v8_lite_or_full(&genome, &OriginalHeader::default(), chain).expect("the step converts"))
    }
}

struct Converted(Migrated);

impl Converted {
    fn genome(&self) -> &GenomeStorageLite<Fiq> {
        let GenomeStorageLiteOrFull::Lite(genome) = &self.0.genome else {
            panic!("lite")
        };
        genome
    }

    fn entry(&self, name: &str) -> &ModulatorEntry {
        self.0
            .report
            .modulators
            .iter()
            .find(|entry| entry.name == name)
            .expect("the modulator is in the report")
    }

    fn modulator(&self, name: &str) -> &ModulatorContainer {
        self.genome()
            .get_modulators()
            .values()
            .find(|modulator| modulator.get_name() == name)
            .unwrap_or_else(|| panic!("{:?}", self.entry(name)))
    }

    fn area(&self, old_id: &str) -> &AreaEntry {
        self.0
            .report
            .areas
            .iter()
            .find(|entry| entry.old_id == old_id)
            .expect("the area is in the report")
    }

    fn new_id(&self, old_id: &str) -> Option<&str> {
        self.area(old_id).new_id.as_deref()
    }

    fn connection(&self, place: usize) -> &ConnectionEntry {
        &self.0.report.connections[place]
    }

    /// The names of the modulators on the list of an area
    fn names_on_area(&self, old_id: &str) -> Vec<&str> {
        let new_id = self.new_id(old_id).expect("the area converted");
        let (_, area) = self
            .genome()
            .get_cortical_areas()
            .iter()
            .find(|(id, _)| id.to_string() == new_id)
            .expect("the area is there");
        self.names(area.get_modulators())
    }

    /// The same for the only mapping entry, and for the only learned mapping
    fn names_on_mapping(&self) -> Vec<&str> {
        let mut entries = self
            .genome()
            .get_mappings_voxel_to_voxel()
            .values()
            .flat_map(|mapping| mapping.get_mappings().values());
        let (entry, None) = (entries.next().expect("a mapping"), entries.next()) else {
            panic!("several entries")
        };
        self.names(entry.modulators())
    }

    fn names(&self, list: &[crate::feagi_genome::basis::modulator::ModulatorID]) -> Vec<&str> {
        list.iter().map(|id| self.genome().get_modulators()[id].get_name()).collect()
    }
}

const fn timing(duration_bursts: u16, pause_bursts: u16) -> ModulatorTiming {
    ModulatorTiming {
        duration_bursts,
        pause_bursts,
    }
}

//endregion

//region Modulators

#[test]
fn every_kind_is_carried_with_its_strength() {
    let kinds = [
        ("neuro.firing_threshold", ModulatorKind::FiringThreshold),
        ("neuro.leak", ModulatorKind::Leak),
        ("neuro.constant_leak", ModulatorKind::ConstantLeak),
        ("neuro.firing_probability", ModulatorKind::FiringProbability),
        ("synaptic.transmission_gain", ModulatorKind::TransmissionGain),
        ("synaptic.gate", ModulatorKind::Gate),
        ("synaptic.reward", ModulatorKind::Reward),
        ("synaptic.learning_rate", ModulatorKind::LearningRate),
        ("memory.formation", ModulatorKind::MemoryFormation),
        ("memory.freeze", ModulatorKind::MemoryFreeze),
    ];
    for (name, kind) in kinds {
        let graded = with(
            modulator(name, 12.5, &custom(A)),
            &[("graded", json!(true)), ("full_scale_potential", json!(2.5))],
        );
        let converted = Old::new()
            .modulator("fixed", modulator(name, 40.0, &custom(A)))
            .modulator("graded", graded)
            .convert();
        let settings = converted.modulator("fixed").get_settings();
        assert_eq!(
            (settings.kind(), settings.magnitude_percent(), settings.strength()),
            (kind, 40.0, ModulatorStrength::Fixed),
            "{name}"
        );
        let settings = converted.modulator("graded").get_settings();
        assert_eq!(
            (settings.kind(), settings.magnitude_percent(), settings.strength()),
            (kind, 12.5, ModulatorStrength::Graded { full_scale: 2.5 })
        );
        assert_eq!(
            (converted.0.report.counts.modulators_total, converted.0.report.counts.modulators_converted),
            (2, 2)
        );
        assert_eq!(
            converted.entry("fixed").new_id.as_deref(),
            converted.0.report.ids.modulators.get("fixed").map(String::as_str)
        );
    }
}

#[test]
fn the_same_file_gives_the_same_ids_and_another_name_another_one() {
    let id = |name| {
        Old::new()
            .modulator(name, modulator("synaptic.gate", 100.0, &custom(A)))
            .convert()
            .0
            .report
            .ids
            .modulators[name]
            .clone()
    };
    assert_eq!(id("gate"), id("gate"));
    assert_ne!(id("gate"), id("door"));
}

#[test]
fn what_can_not_be_carried_is_left_out_with_its_driver_and_says_why() {
    let own = || driver(9);
    let gate = |changes: &[(&str, Value)]| with(modulator("synaptic.gate", 100.0, &own()), changes);
    let cases = [
        (
            "capture",
            with(gate(&[]), &[("type", json!("memory.capture"))]),
            driver_area(5, 0),
            SkipReason::ModulatorWaits,
        ),
        (
            "forget",
            with(gate(&[]), &[("type", json!("memory.forget"))]),
            driver_area(5, 0),
            SkipReason::ModulatorWaits,
        ),
        (
            "a kind nobody knows",
            with(gate(&[]), &[("type", json!("synaptic.magic"))]),
            driver_area(5, 0),
            SkipReason::ModulatorKind,
        ),
        (
            "no magnitude",
            with(gate(&[]), &[("magnitude_percent", json!(null))]),
            driver_area(5, 0),
            SkipReason::ModulatorSettings,
        ),
        (
            "below -100 percent",
            with(gate(&[]), &[("magnitude_percent", json!(-101))]),
            driver_area(5, 0),
            SkipReason::ModulatorSettings,
        ),
        (
            "graded without a full scale",
            with(gate(&[]), &[("graded", json!(true))]),
            driver_area(5, 0),
            SkipReason::ModulatorSettings,
        ),
        (
            "a spike train without an end",
            gate(&[]),
            driver_area(0, 0),
            SkipReason::ModulatorSettings,
        ),
        (
            "a limit without a spike train",
            gate(&[]),
            with(driver_area(5, 0), &[("spike_train", json!(false))]),
            SkipReason::ModulatorDriverLimit,
        ),
    ];
    for (what, modulator, area, reason) in cases {
        let converted = Old::new()
            .area(own(), area)
            .modulator("one", modulator)
            .connect(&custom(A), &own(), rule(&[]))
            .convert();
        assert_eq!(converted.entry("one").skip_reason, Some(reason), "{what}");
        assert!(converted.genome().get_modulators().is_empty(), "{what}");
        assert_eq!(converted.area(&own()).skip_reason, Some(SkipReason::AreaModulatorUnused), "{what}");
        assert_eq!(converted.connection(0).skip_reason, Some(SkipReason::ConnectionDestination), "{what}");
    }
}

/// The duration and the pause come from the driver area, as the old core never looks at those of the modulator. The area has none of its own
#[test]
fn a_driver_of_its_own_gives_the_modulator_its_timing() {
    let gate = |duration: u64| {
        with(
            modulator("synaptic.gate", 100.0, &driver(9)),
            &[("effect_duration_bursts", json!(duration))],
        )
    };
    for (area, says, expected) in [
        (driver_area(20, 0), 20, timing(20, 1)),
        (driver_area(20, 0), 5, timing(20, 1)),
        (driver_area(1, 0), 5, timing(1, 1)),
        (driver_area(5, 3), 5, timing(5, 3)),
        (with(driver_area(5, 3), &[("refractory_period", json!(2))]), 5, timing(5, 5)),
        // Without a spike train it fires as it is stimulated
        (with(driver_area(0, 0), &[("spike_train", json!(false))]), 1, timing(1, 0)),
    ] {
        let converted = Old::new().area(driver(9), area.clone()).modulator("gate", gate(says)).convert();
        let modulator = converted.modulator("gate");
        assert_eq!(modulator.get_settings().timing(), expected, "{area}");
        let own = modulator.get_own_driver().expect("it made its driver");
        assert!(CSTProcessingModulatorDriver::owns_cortical_identifier(&own));
        let entry = converted.entry("gate");
        assert_eq!(
            (entry.duration_bursts, entry.pause_bursts, entry.is_own_driver),
            (Some(expected.duration_bursts), Some(expected.pause_bursts), true)
        );
        // Both numbers are named where they differ
        let names_both = entry
            .notes
            .iter()
            .any(|note| note.contains(&format!("{says} bursts")) && note.contains(&format!("area {}", expected.duration_bursts)));
        assert_eq!(names_both, says != u64::from(expected.duration_bursts), "{:?}", entry.notes);
        let settings = converted
            .0
            .areas
            .iter()
            .find(|area| area.old_id == driver(9))
            .expect("the driver converted")
            .settings
            .model
            .clone()
            .expect("a legacy area");
        assert_eq!(
            (settings.consecutive_fire_count_max, settings.snooze_period, settings.refractory_period),
            (0, 0.0, 0.0)
        );
        assert_eq!(converted.area(&driver(9)).new_id, Some(own.to_string()));
        let root = converted.genome().get_root_brain_region_id();
        assert!(
            format!("{:?}", converted.genome().get_cortical_areas()[&own]).contains(&format!("{root:?}")),
            "it stays in the root region"
        );
    }
}

#[test]
fn an_existing_area_counts_every_fire_and_keeps_its_own_settings() {
    let watched = driver_area(7, 2);
    let watched = with(watched, &[("spike_train", json!(null)), ("refractory_period", json!(1))]);
    let of = |duration: u64| {
        with(
            modulator("synaptic.reward", 100.0, &custom(9)),
            &[("effect_duration_bursts", json!(duration))],
        )
    };
    let converted = Old::new()
        .area(custom(9), watched)
        .modulator("plain", of(1))
        .modulator("other", of(5))
        .convert();
    for (name, is_noted) in [("plain", false), ("other", true)] {
        let modulator = converted.modulator(name);
        assert_eq!(modulator.get_settings().timing(), ModulatorTiming::EVERY_FIRE);
        assert_eq!(
            modulator.get_driver().map(|driver| driver.to_string()).as_deref(),
            converted.new_id(&custom(9))
        );
        assert_eq!(modulator.get_own_driver(), None);
        assert_eq!(
            converted.entry(name).notes.iter().any(|note| note == NOTE_MODULATOR_EXISTING_DRIVER),
            is_noted
        );
    }
    let settings = converted
        .0
        .areas
        .iter()
        .find(|area| area.old_id == custom(9))
        .unwrap()
        .settings
        .model
        .clone()
        .unwrap();
    assert_eq!(
        (settings.consecutive_fire_count_max, settings.snooze_period, settings.refractory_period),
        (7, 2.0, 1.0)
    );
}

/// A core area is an area like any other here: it keeps its fixed ID, and the modulator counts each of its fires
#[test]
fn a_core_area_drives_a_modulator_and_has_one_on_its_list() {
    let pleasure = STANDARD.encode(b"___pleas");
    let converted = Old::new()
        .area(pleasure.clone(), with(area("Pleasure"), &[("modulators", json!(["leak"]))]))
        .modulator("reward", modulator("synaptic.reward", 100.0, &pleasure))
        .modulator("leak", modulator("neuro.leak", 50.0, &custom(C)))
        .connect(&custom(A), &custom(B), rule(&["reward"]))
        .convert();
    let reward = converted.modulator("reward");
    assert_eq!(reward.get_settings().timing(), ModulatorTiming::EVERY_FIRE);
    assert_eq!(reward.get_driver().map(|driver| driver.to_string()), Some(pleasure.clone()));
    assert_eq!(converted.new_id(&pleasure), Some(pleasure.as_str()));
    assert_eq!(converted.names_on_area(&pleasure), ["leak"]);
}

#[test]
fn a_driver_that_is_not_there_leaves_the_modulator_without_one() {
    let bad_area = with(area("Bad"), &[("block_boundaries", json!(null))]);
    for driver in [custom(9), custom(8), driver(7)] {
        let old = Old::new()
            .area(custom(8), bad_area.clone())
            .modulator("gate", modulator("synaptic.gate", 100.0, &driver));
        let converted = old.connect(&custom(A), &custom(B), rule(&["gate"])).convert();
        assert_eq!(converted.modulator("gate").get_driver(), None);
        let entry = converted.entry("gate");
        assert!(
            entry.notes.iter().any(|note| note == NOTE_MODULATOR_NO_DRIVER) && entry.users == 1,
            "{entry:?}"
        );
        assert_eq!(converted.names_on_mapping(), ["gate"], "its gate stays closed, and does not open");
    }
}

#[test]
fn a_driver_no_modulator_names_and_one_of_two_modulators() {
    let converted = Old::new().area(driver(9), driver_area(5, 0)).convert();
    assert_eq!(converted.area(&driver(9)).skip_reason, Some(SkipReason::AreaModulatorUnused));
    let gate = || modulator("synaptic.gate", 100.0, &driver(9));
    let converted = Old::new()
        .area(driver(9), driver_area(5, 0))
        .modulator("first", gate())
        .modulator("second", gate())
        .convert();
    assert!(converted.entry("first").converted);
    assert_eq!(converted.entry("second").skip_reason, Some(SkipReason::ModulatorDriverTaken));
    let converted = Old::new()
        .area(driver(9), with(driver_area(5, 0), &[("block_boundaries", json!([2, 1, 1]))]))
        .modulator("gate", gate())
        .convert();
    assert_eq!(converted.area(&driver(9)).skip_reason, Some(SkipReason::AreaModulatorSize));
    assert_eq!(converted.modulator("gate").get_driver(), None);
}

/// Users see modulators that nothing lists, and a classifier can be the reason that one is there
#[test]
fn a_modulator_that_nothing_lists_is_carried_and_a_classifier_that_names_it_is_said() {
    let gate = modulator("synaptic.reward", 100.0, &custom(A));
    let mut old = Old::new().modulator("named", gate.clone()).modulator("not named", gate);
    old.classifiers = Some(json!({"one": {"reward_modulator_ids": ["named", 5]}}));
    let converted = old.convert();
    for (name, is_named) in [("named", true), ("not named", false)] {
        let entry = converted.entry(name);
        assert!(entry.converted && entry.users == 0);
        assert_eq!(entry.notes.iter().any(|note| note == NOTE_MODULATOR_OF_CLASSIFIER), is_named);
    }
}

#[test]
fn a_driver_that_something_reads_is_said_as_it_fires_less_often_now() {
    let gate = || with(modulator("synaptic.gate", 100.0, &driver(9)), &[("effect_duration_bursts", json!(5))]);
    let read = Old::new()
        .area(driver(9), driver_area(5, 0))
        .modulator("gate", gate())
        .connect(&driver(9), &custom(B), rule(&[]))
        .convert();
    assert!(read.connection(0).converted && read.entry("gate").notes.iter().any(|note| note == NOTE_MODULATOR_DRIVER_IS_READ));
    let written = Old::new()
        .area(driver(9), driver_area(5, 0))
        .modulator("gate", gate())
        .connect(&custom(B), &driver(9), rule(&[]))
        .convert();
    assert!(written.connection(0).converted && written.entry("gate").notes.is_empty());
}

//endregion

//region Lists

#[test]
fn lists_keep_their_order_and_name_what_is_dropped() {
    let watch = |kind| modulator(kind, 50.0, &custom(C));
    let old = Old::new()
        .area(
            old_id(b'm', 9),
            with(area("Memory"), &[("is_mem_type", json!(true)), ("modulators", json!(["freeze", "leak"]))]),
        )
        .modulator("leak", watch("neuro.leak"))
        .modulator("threshold", watch("neuro.firing_threshold"))
        .modulator("gate", watch("synaptic.gate"))
        .modulator("reward", watch("synaptic.reward"))
        .modulator("freeze", watch("memory.freeze"))
        .modulator("capture", watch("memory.capture"));
    let old = old.change(&custom(A), "modulators", json!(["threshold", "gate", "unknown", "leak", 7, "threshold"]));
    let converted = old
        .connect(&custom(A), &custom(B), rule(&["reward", "missing", "gate", "leak", "capture"]))
        .convert();
    assert_eq!(converted.names_on_area(&custom(A)), ["threshold", "leak"]);
    let notes = &converted.area(&custom(A)).notes;
    for part in [
        "\"gate\" it names acts on something else",
        "\"unknown\", which is not in the file",
        "\"threshold\" twice",
    ] {
        assert!(notes.iter().any(|note| note.contains(part)), "{part}: {notes:?}");
    }
    assert_eq!(converted.names_on_area(&old_id(b'm', 9)), ["freeze"]);
    assert_eq!(converted.names_on_mapping(), ["reward", "gate"]);
    let notes = &converted.connection(0).notes;
    assert!(
        notes.iter().any(|note| note.contains("\"missing\"")) && notes.iter().any(|note| note.contains("\"leak\"")),
        "{notes:?}"
    );
    assert_eq!(converted.entry("gate").users, 1);
}

/// A gate the file does not have is dropped, and the connection runs open, as in the old core. One that is there but can't be carried would
/// change what the connection does, so that is skipped
#[test]
fn a_connection_whose_modulator_is_left_out_is_skipped_and_an_area_runs_without_it() {
    let refused = |kind| modulator(kind, -500.0, &custom(C));
    let old = || {
        Old::new()
            .modulator("gate", refused("synaptic.gate"))
            .modulator("leak", refused("neuro.leak"))
            .area(old_id(b'm', 9), with(area("M"), &[("is_mem_type", json!(true))]))
    };
    let converted = old()
        .change(&custom(A), "modulators", json!(["leak"]))
        .connect(&custom(A), &custom(B), rule(&["gate"]))
        .convert();
    assert_eq!(converted.connection(0).skip_reason, Some(SkipReason::ConnectionModulators));
    assert!(
        converted.area(&custom(A)).converted
            && converted
                .area(&custom(A))
                .notes
                .iter()
                .any(|note| note.contains("\"leak\" it names is not carried"))
    );
    assert!(converted.names_on_area(&custom(A)).is_empty());
    let converted = old().connect(&old_id(b'm', 9), &custom(B), learned(&["gate"])).convert();
    assert_eq!(converted.connection(0).skip_reason, Some(SkipReason::ConnectionModulators));
    let converted = Old::new().connect(&custom(A), &custom(B), rule(&["gate"])).convert();
    assert!(converted.connection(0).converted && converted.names_on_mapping().is_empty());
}

/// The old core keeps one set of learning settings per pair, the last rule's, and its modulators are part of it
#[test]
fn rules_of_a_pair_that_learn_with_different_modulators_are_skipped() {
    let old = || {
        let watch = |kind| modulator(kind, 50.0, &custom(C));
        Old::new()
            .modulator("one", watch("synaptic.reward"))
            .modulator("two", watch("synaptic.reward"))
            .area(old_id(b'm', 9), with(area("M"), &[("is_mem_type", json!(true))]))
    };
    let pair = |first: Value, second: Value| {
        let converted = old()
            .connect(&custom(A), &custom(B), first)
            .connect(&custom(A), &custom(B), second)
            .convert();
        [0, 1].map(|place| converted.connection(place).skip_reason)
    };
    let differs = Some(SkipReason::ConnectionPlasticPairDiffers);
    assert_eq!(pair(learning(&["one"]), learning(&["two"])), [differs.clone(), differs.clone()]);
    assert_eq!(pair(learning(&["one"]), learning(&[])), [differs.clone(), differs]);
    assert_eq!(pair(learning(&["one"]), learning(&["one"])), [None, None]);
    // Fixed connections each have their own
    assert_eq!(pair(rule(&["one"]), rule(&[])), [None, None]);

    let memory = old_id(b'm', 9);
    let learned_pair = |first: Value, second: Value| old().connect(&memory, &custom(B), first).connect(&memory, &custom(B), second).convert();
    let converted = learned_pair(learned(&["one"]), learned(&["two"]));
    assert_eq!(converted.connection(0).skip_reason, Some(SkipReason::ConnectionLearnedPairDiffers));
    let converted = learned_pair(learned(&["one"]), learned(&["one"]));
    let mapping = converted
        .genome()
        .get_learned_mappings()
        .values()
        .next()
        .expect("the learned mapping is made");
    assert_eq!(converted.names(&mapping.modulators), ["one"]);
}

#[test]
fn a_connection_that_learns_into_the_area_of_its_reward_is_skipped() {
    for watched in [custom(C), driver(9)] {
        let old = Old::new()
            .area(driver(9), driver_area(5, 0))
            .modulator("reward", modulator("synaptic.reward", 100.0, &watched));
        let old = old
            .connect(&custom(A), &custom(B), learning(&["reward"]))
            .connect(&custom(A), &watched, learning(&[]));
        let converted = old.connect(&custom(B), &watched, rule(&[])).convert();
        let reasons: Vec<_> = converted
            .0
            .report
            .connections
            .iter()
            .map(|entry| (entry.destination.clone(), entry.skip_reason))
            .collect();
        let skipped: Vec<_> = reasons.iter().filter(|(_, reason)| reason.is_some()).collect();
        assert_eq!(
            skipped,
            [&(watched.clone(), Some(SkipReason::ConnectionLearningIntoReward))],
            "{reasons:?}"
        );
    }
}

#[test]
fn a_spike_train_on_an_ordinary_area_is_left_out_with_a_note() {
    let converted = Old::new()
        .change(&custom(A), "spike_train", json!(true))
        .change(&custom(B), "spike_train", json!(false))
        .convert();
    let is_noted = |tag| converted.area(&custom(tag)).notes.iter().any(|note| note == NOTE_SPIKE_TRAIN);
    assert!(converted.area(&custom(A)).converted && is_noted(A) && !is_noted(B));
}

//endregion

/// Everything at once: it saves, loads and saves to the same bytes, no key is left unaccounted for, and the digest knows the modulators
#[test]
fn a_converted_genome_with_modulators_survives_its_file() {
    let old = |percent: f64, list: &[&str]| {
        Old::new()
            .area(driver(9), driver_area(20, 0))
            .area(old_id(b'm', 9), with(area("M"), &[("is_mem_type", json!(true))]))
            .modulator("reward", modulator("synaptic.reward", percent, &driver(9)))
            .modulator("leak", modulator("neuro.leak", 100.0, &custom(C)))
            .modulator("nothing", modulator("memory.freeze", 100.0, &custom(77)))
            .change(&custom(A), "modulators", json!(["leak"]))
            .connect(&custom(A), &custom(B), learning(list))
            .connect(&old_id(b'm', 9), &custom(B), learned(&["reward"]))
            .connect(&custom(C), &driver(9), rule(&[]))
            .convert()
    };
    let converted = old(100.0, &["reward"]);
    assert_eq!(
        converted.0.report.counts.connections_converted, 3,
        "{:?}",
        converted.0.report.skipped_by_reason
    );
    assert!(
        converted.0.report.unaccounted_keys.is_empty(),
        "{:?}",
        converted.0.report.unaccounted_keys
    );
    let first = converted.0.genome.to_file_bytes().expect("it saves");
    let loaded = GenomeStorageLiteOrFull::<Fiq>::from_file_bytes(&first).expect("it loads");
    assert_eq!(first, loaded.to_file_bytes().expect("it saves again"));
    let digest = |converted: Converted| converted.0.report.digest;
    assert_eq!(digest(old(100.0, &["reward"])), digest(converted));
    assert_ne!(digest(old(100.0, &["reward"])), digest(old(50.0, &["reward"])));
    assert_ne!(digest(old(100.0, &["reward"])), digest(old(100.0, &[])));
}

//region The report's digest

/// Sensor and motor areas and fixed connections, no modulator
fn plain() -> Old {
    // A sensor and a motor id: the direction, the code of the unit, the coding and the group
    let sensor = STANDARD.encode(*b"iinf\0\0\0\0");
    let motor = STANDARD.encode(*b"omot\x05\0\x01\0");
    Old::new()
        .area(sensor, area("Sensor"))
        .area(motor, area("Motor"))
        .connect(&custom(A), &custom(B), rule(&[]))
}

fn learns() -> Old {
    Old::new()
        .area(old_id(b'm', 9), with(area("M"), &[("is_mem_type", json!(true))]))
        .connect(&custom(A), &custom(B), learning(&[]))
        .connect(&old_id(b'm', 9), &custom(B), learned(&[]))
}

/// One gate on the connection from A to B
fn gated(changes: &[(&str, Value)], driver: &str) -> Old {
    Old::new()
        .modulator("gate", with(modulator("synaptic.gate", 50.0, driver), changes))
        .connect(&custom(A), &custom(B), rule(&["gate"]))
}

fn digest(old: Old) -> String {
    old.convert().0.report.digest
}

/// A digest must not change with the place or name of a Rust type, so it is recorded here
#[test]
fn the_digest_of_a_genome_stays_the_same() {
    let none = custom(9);
    let digests = [plain(), learns(), gated(&[], &none), gated(&[], &custom(C))].map(digest);
    assert_eq!(
        digests,
        [
            "c686956265a5fc913fac16c5af79f3c61feec41541e84adc87925920ce7c0199",
            "e6bca462ecfa5d72041040fdb3e0d819eb307c25e2c6bc19b1c2d6502a04c99e",
            "08e17d3168bc6e40b76f93211343013ffe515859fa5628c3226644b4524c9c42",
            "8470923de68a7feeb710913f230c97765e4b6a117549e1c5b91dc7f319e9589f",
        ]
    );
}

/// The digest takes a modulator field by field. A new field shows here, and has to go into `digest_modulator`
#[test]
fn the_digest_knows_every_field_of_a_modulator() {
    let converted = gated(&[], &custom(9)).convert();
    assert_eq!(
        format!("{:?}", converted.modulator("gate")),
        "ModulatorContainer { name: \"gate\", settings: ModulatorSettings { kind: Gate, magnitude_percent: 50.0, strength: Fixed, \
         timing: ModulatorTiming { duration_bursts: 1, pause_bursts: 0 } }, driver: None }"
    );
}

#[test]
fn another_driver_or_setting_of_a_modulator_gives_another_digest() {
    let graded = |full_scale: f64| gated(&[("graded", json!(true)), ("full_scale_potential", json!(full_scale))], &custom(C));
    let own = |limit, rest| gated(&[], &driver(1)).area(driver(1), driver_area(limit, rest));
    let digests = [
        gated(&[], &custom(9)),
        gated(&[], &custom(C)),
        gated(&[], &custom(B)),
        gated(&[("magnitude_percent", json!(60.0))], &custom(C)),
        gated(&[("type", json!("synaptic.transmission_gain"))], &custom(C)),
        graded(2.0),
        graded(3.0),
        own(2, 1),
        own(3, 1),
        own(2, 4),
    ]
    .map(digest);
    let different: std::collections::BTreeSet<&String> = digests.iter().collect();
    assert_eq!(different.len(), digests.len(), "{digests:?}");
}

//endregion
