//! Plays the input recorded from the old core on the new core, with the converted genome the old
//! core ran, and compares every fire of every burst, both ways.
//!
//! Two kinds of replay. The small made-up circuits in `replay_recordings/circuit/`,
//! `replay_recordings/firing_rules/` and `replay_recordings/core_areas/` are in the repository and always run, with controls that must find a difference. The four reference
//! genomes are not in the repository: `FEAGI_REFERENCE_SET` names the folder that holds them,
//! `genomes/`, and a folder of `recordings/` for every replay below.

// The helpers sit in a folder of the test's name, so cargo does not take them for tests
#[path = "replay_recordings/all_genomes.rs"]
mod all_genomes;
#[path = "replay_recordings/brain.rs"]
mod brain;
#[path = "replay_recordings/memory_part.rs"]
mod memory_part;
#[path = "replay_recordings/player.rs"]
mod player;
#[path = "replay_recordings/recording.rs"]
mod recording;

use brain::Brain;
use crate::basis::parallelism::block_on_thread;
use crate::feagi_connectome::connectome_burst::burst_basis::burst_engine::BurstEngine;
use crate::feagi_migrator::{migrate_genome, Migrated};
use recording::{genome_path, RecordedFire, RecordedInput, Recording};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// The recordings to replay, by the name of their folder in `recordings/`
const RECORDINGS: [&str; 4] = ["and", "colour", "pose", "dist"];

/// How many times each genome is loaded afresh and replayed. The genome manager loads areas and mappings
/// in the order of their IDs, so every replay must fire alike
const RUNS: usize = 10;

/// The id the old core gives its Power area, which is the base 64 text of its name
const OLD_POWER_ID: &str = "X19fcG93ZXI=";

/// What a replay without a difference found. Power is compared, but not counted
#[derive(Debug)]
struct Totals {
    stimulated_fires: usize,
    driven_fires: usize,
}

/// The first place the two cores differ
#[derive(Debug)]
struct Difference {
    first_burst: usize,
    old_area: String,
    area_name: String,
    /// In the old core's burst and area, up to 10 voxels each way
    missing_voxels: Vec<[usize; 3]>,
    extra_voxels: Vec<[usize; 3]>,
    /// Over all bursts and areas
    missing: usize,
    extra: usize,
}

impl Difference {
    fn message(&self, name: &str) -> String {
        format!(
            "{name}: the cores first differ in burst {} in area {}. missing from the new core (up to 10): {:?}. extra in the new core (up to 10): {:?}. In all: {} missing, {} extra",
            self.first_burst, self.area_name, self.missing_voxels, self.extra_voxels, self.missing, self.extra
        )
    }
}

/// Fails on what the replay cannot stand behind: parts of the genome that did not convert but matter
/// to the recording, and areas the recording cannot be compared in
fn check_conversion(name: &str, migrated: &Migrated, recording: &Recording, power_left_out: Option<&str>) {
    // Whole genomes are compared by their ordinary fires only: the memory part has its own test
    assert!(
        recording.memory_fires.is_empty(),
        "{name}: the recording has {} memory fires, which the replay of whole genomes cannot play",
        recording.memory_fires.len()
    );
    let skipped_connections: Vec<String> = migrated
        .report
        .connections
        .iter()
        .filter(|connection| !connection.converted)
        .map(|connection| {
            format!(
                "{} -> {} ({})",
                connection.source,
                connection.destination,
                connection.skip_reason.map_or(String::from("no reason given"), |reason| reason.to_string())
            )
        })
        .collect();
    assert!(
        skipped_connections.is_empty(),
        "{name}: the conversion skipped connections: {skipped_connections:?}"
    );

    let fired_areas: BTreeSet<&str> = recording.fires.iter().map(|fire| fire.old_area.as_str()).collect();
    for area in migrated.report.areas.iter().filter(|area| !area.converted) {
        let left_out = power_left_out == Some(area.old_id.as_str());
        assert!(
            left_out || !fired_areas.contains(area.old_id.as_str()),
            "{name}: area {} was skipped ({}), but it fires in the recording",
            area.name,
            area.skip_reason.map_or(String::from("no reason given"), |reason| reason.to_string())
        );
    }
    let converted: BTreeSet<&str> = migrated.areas.iter().map(|area| area.old_id.as_str()).collect();
    for old_area in &fired_areas {
        assert!(
            converted.contains(old_area) || power_left_out == Some(*old_area),
            "{name}: area {old_area} fires in the recording and is not in the converted genome"
        );
    }

    for area in &migrated.areas {
        assert!(
            area.neurons_per_voxel <= 1,
            "{name}: area {} has {} neurons per voxel, and the recording is per voxel",
            area.name,
            area.neurons_per_voxel
        );
        let recorded = recording
            .areas
            .get(&area.old_id)
            .unwrap_or_else(|| panic!("{name}: area {} ({}) is not in the recording's areas", area.name, area.old_id));
        assert_eq!(
            area.dimensions, recorded.dimensions,
            "{name}: area {} has other dimensions than the old core's",
            area.name
        );
        assert_eq!(
            area.neurons_per_voxel, recorded.neurons_per_voxel,
            "{name}: area {} has other neurons per voxel than the old core's",
            area.name
        );
    }
}

/// Runs every burst of the recording, reading one frame of fires after each
fn run_bursts(name: &str, brain: &mut Brain, compared: &BTreeSet<String>, last_burst: usize, expected_change_counter: u16) -> BTreeSet<RecordedFire> {
    let mut fires = BTreeSet::new();
    for burst in 0..=last_burst {
        block_on_thread(brain.engine.run_burst(true));
        let frame = brain
            .receiver
            .try_recv()
            .unwrap_or_else(|_| panic!("{name}: no frame of fires after burst {burst}"));
        assert!(
            brain.receiver.try_recv().is_err(),
            "{name}: more than one frame of fires after burst {burst}"
        );
        assert_eq!(
            frame.change_counter.0, expected_change_counter,
            "{name}: the change counter of the frame after burst {burst}"
        );
        let bytes = frame.bit_data.store();
        for (old_area, area) in brain.areas.iter().filter(|(old_area, _)| compared.contains(*old_area)) {
            for (neuron, voxel) in area.voxel_of_neuron.iter().enumerate() {
                if bytes[area.start_byte + neuron / 8] >> (neuron % 8) & 1 == 1 {
                    fires.insert(RecordedFire {
                        burst,
                        old_area: old_area.clone(),
                        voxel: *voxel,
                    });
                }
            }
        }
    }
    fires
}

/// Finds the first burst the cores differ in, with the area and up to 10 voxels each way
fn find_difference(recording: &Recording, missing: &BTreeSet<RecordedFire>, extra: &BTreeSet<RecordedFire>) -> Difference {
    let first = missing.iter().chain(extra.iter()).min().expect("a difference");
    let voxels = |fires: &BTreeSet<RecordedFire>| -> Vec<[usize; 3]> {
        fires
            .iter()
            .filter(|fire| fire.burst == first.burst && fire.old_area == first.old_area)
            .take(10)
            .map(|fire| fire.voxel)
            .collect()
    };
    Difference {
        first_burst: first.burst,
        old_area: first.old_area.clone(),
        area_name: recording.areas[&first.old_area].name.clone(),
        missing_voxels: voxels(missing),
        extra_voxels: voxels(extra),
        missing: missing.len(),
        extra: extra.len(),
    }
}

/// Loads the converted genome afresh, plays `inputs` on it, and gives the fires of the `compared`
/// areas in bursts 0 to `last_burst`
fn play(name: &str, migrated: Migrated, inputs: &[RecordedInput], compared: &BTreeSet<String>, last_burst: usize) -> BTreeSet<RecordedFire> {
    let mut brain = brain::load(migrated).unwrap_or_else(|error| panic!("{name}: loading failed: {error}"));
    let areas_in_genome = brain.change_counter as usize;
    player::add_player(&mut brain.engine, inputs, &brain.areas, areas_in_genome).unwrap_or_else(|error| panic!("{name}: {error}"));
    let expected_change_counter = if inputs.is_empty() {
        areas_in_genome
    } else {
        areas_in_genome + player::PLAYER_AREAS
    };
    run_bursts(name, &mut brain, compared, last_burst, expected_change_counter as u16)
}

/// Converts the genome, loads it afresh, plays the recorded input, and compares every fire
fn replay_once(genome: &[u8], name: &str, recording: &Recording, say: bool) -> Result<Totals, Difference> {
    let migrated = migrate_genome(genome).unwrap_or_else(|error| panic!("{name}: cannot convert the genome: {error}"));

    // Power of the old genome with a fire limit stops firing for a while, which is not the Power of
    // the new core. A genome with no Power gets one from the old core that drives nothing. Both are
    // left out of the comparison
    let in_genome = migrated.report.areas.iter().any(|area| area.old_id == OLD_POWER_ID);
    let power_left_out = if !in_genome {
        if say {
            println!("{name}: Power left out, the genome has none and the old core made its own");
        }
        Some(OLD_POWER_ID.to_string())
    } else {
        let limit = recording.areas.get(OLD_POWER_ID).map_or(0, |area| area.consecutive_fire_limit);
        if limit > 0 && say {
            println!("{name}: Power left out, the old genome gives it a fire limit of {limit}");
        }
        (limit > 0).then(|| OLD_POWER_ID.to_string())
    };
    check_conversion(name, &migrated, recording, power_left_out.as_deref());

    let power_kind: BTreeSet<String> = migrated
        .areas
        .iter()
        .filter(|area| area.kind == "power")
        .map(|area| area.old_id.clone())
        .chain(std::iter::once(OLD_POWER_ID.to_string()))
        .collect();
    let compared: BTreeSet<String> = migrated
        .areas
        .iter()
        .map(|area| area.old_id.clone())
        .filter(|old_id| Some(old_id) != power_left_out.as_ref())
        .collect();

    let actual = play(name, migrated, &recording.inputs, &compared, recording.last_burst);
    let expected: BTreeSet<RecordedFire> = recording.fires.iter().filter(|fire| compared.contains(&fire.old_area)).cloned().collect();
    assert!(!expected.is_empty(), "{name}: the recording has no fires to compare");

    let missing: BTreeSet<RecordedFire> = expected.difference(&actual).cloned().collect();
    let extra: BTreeSet<RecordedFire> = actual.difference(&expected).cloned().collect();
    if !missing.is_empty() || !extra.is_empty() {
        return Err(find_difference(recording, &missing, &extra));
    }

    let stimulated: BTreeSet<&str> = recording.inputs.iter().map(|input| input.old_area.as_str()).collect();
    let counted = expected.iter().filter(|fire| !power_kind.contains(&fire.old_area));
    let (stimulated_fires, driven_fires) = counted.fold((0, 0), |(stimulated_fires, driven_fires), fire| {
        if stimulated.contains(fire.old_area.as_str()) {
            (stimulated_fires + 1, driven_fires)
        } else {
            (stimulated_fires, driven_fires + 1)
        }
    });
    Ok(Totals {
        stimulated_fires,
        driven_fires,
    })
}

fn replay(set: &Path, name: &str) {
    let recording = Recording::read(&set.join("recordings").join(name)).unwrap_or_else(|error| panic!("{name}: {error}"));
    let path = genome_path(set, &recording);
    let genome = std::fs::read(&path).unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    let started = Instant::now();
    let mut totals = None;
    for run_number in 0..RUNS {
        totals = Some(replay_once(&genome, name, &recording, run_number == 0).unwrap_or_else(|difference| panic!("{}", difference.message(name))));
    }
    let totals = totals.expect("at least one run");
    println!(
        "{name} ({}): fires compared in stimulated areas {}, in areas driven by connections {}; missing 0, extra 0, over {RUNS} runs of {:.1}s each",
        recording.genome_file,
        totals.stimulated_fires,
        totals.driven_fires,
        started.elapsed().as_secs_f32() / RUNS as f32
    );
}

#[test]
#[ignore = "needs the reference set, a folder outside the repository: set FEAGI_REFERENCE_SET to it"]
fn reference_genomes_fire_as_recorded() {
    let set = std::env::var("FEAGI_REFERENCE_SET").expect("FEAGI_REFERENCE_SET must name the folder of the reference set");
    let started = Instant::now();
    for name in RECORDINGS {
        replay(Path::new(&set), name);
    }
    println!("all {} genomes took {:.1}s", RECORDINGS.len(), started.elapsed().as_secs_f32());
}

//region The made-up circuit

// The old ids of the circuit's areas, which are the base 64 text of their names
const EVERY_SECOND: &str = "Y0V2ZXJ5Ml8=";
const EVERY_THIRD: &str = "Y0V2ZXJ5M18=";
const BOTH: &str = "Y0JvdGhfX18=";
const HELD_BACK: &str = "Y0hlbGRCa18=";

/// The fires of the circuit worked out by hand from the old rules, by the name of the area. Power
/// fires every burst, from 0 to 200
const HAND_WORKED_FIRES: [(&str, usize); 5] = [
    ("Every second burst", 600),
    ("Every third burst", 67),
    ("Both", 34),
    ("Held back", 566),
    ("Brain_Power", 201),
];

/// The folder of the first circuit, and of the one that has the firing rules
const FIRST_CIRCUIT: &str = "circuit";
const FIRING_RULES_CIRCUIT: &str = "firing_rules";
/// The circuit with the six core areas besides Power
const CORE_AREAS_CIRCUIT: &str = "core_areas";

fn circuit_folder(circuit: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/feagi_migrator/tests/replay_recordings").join(circuit)
}

fn read_circuit(circuit: &str) -> (String, Recording) {
    let folder = circuit_folder(circuit);
    let recording = Recording::read(&folder).unwrap_or_else(|error| panic!("{circuit}: {error}"));
    let genome =
        std::fs::read_to_string(folder.join(&recording.genome_file)).unwrap_or_else(|error| panic!("{circuit}: cannot read the genome: {error}"));
    (genome, recording)
}

/// Changes one exact piece of the genome text, which must be there exactly once
fn change_once(genome: &str, from: &str, to: &str) -> String {
    assert_eq!(
        genome.matches(from).count(),
        1,
        "the piece of text to change must be in the genome exactly once: {from}"
    );
    genome.replace(from, to)
}

/// Checks that a circuit driven by Power alone has the fires worked out by hand, and then fires as recorded in `RUNS` fresh loads.
/// `driven_fires` is the fires of all areas but Power
fn assert_fires_as_recorded(circuit: &str, hand_worked_fires: &[(&str, usize)], driven_fires: usize) {
    let (genome, recording) = read_circuit(circuit);
    assert_eq!(recording.last_burst, 200);
    assert!(recording.inputs.is_empty(), "nothing but Power drives the circuit");

    // The old core's recording is the fires worked out by hand
    for (name, fires) in hand_worked_fires {
        let recorded = recording
            .fires
            .iter()
            .filter(|fire| recording.areas[&fire.old_area].name == *name)
            .count();
        assert_eq!(recorded, *fires, "the recorded fires of area {name}");
    }
    assert_eq!(
        recording.fires.len(),
        hand_worked_fires.iter().map(|(_, fires)| fires).sum::<usize>(),
        "an area fires that is not worked out by hand"
    );

    for run_number in 0..RUNS {
        let totals = replay_once(genome.as_bytes(), circuit, &recording, run_number == 0)
            .unwrap_or_else(|difference| panic!("{}", difference.message(circuit)));
        assert_eq!(
            (totals.stimulated_fires, totals.driven_fires),
            (0, driven_fires),
            "fires compared outside Power"
        );
    }
}

#[test]
fn a_circuit_driven_by_power_fires_as_recorded() {
    assert_fires_as_recorded(FIRST_CIRCUIT, &HAND_WORKED_FIRES, 1267);
}

/// Plays the recording of a circuit on its genome after one change, which must make the cores differ
fn control_of(circuit: &str, from: &str, to: &str) -> Difference {
    let (genome, recording) = read_circuit(circuit);
    let changed = change_once(&genome, from, to);
    replay_once(changed.as_bytes(), "control", &recording, false).expect_err("the change did not make the cores differ")
}

/// Plays the recording of the first circuit on its genome after one change, which must make the cores differ
fn control(from: &str, to: &str) -> Difference {
    control_of(FIRST_CIRCUIT, from, to)
}

#[test]
fn control_a_threshold_a_hundred_times_higher_loses_fires() {
    let difference = control(
        r#""_____10c-Y0JvdGhfX18=-nx-fire_t-f": 2.0"#,
        r#""_____10c-Y0JvdGhfX18=-nx-fire_t-f": 200.0"#,
    );
    assert_eq!((difference.old_area.as_str(), difference.first_burst), (BOTH, 2));
    // Both fires 34 times, and no fire is extra
    assert_eq!((difference.missing, difference.extra), (34, 0));
}

#[test]
fn control_no_strength_from_the_third_to_the_held_back_area_adds_fires() {
    let difference = control(r#""postSynapticCurrent_multiplier": -1.0"#, r#""postSynapticCurrent_multiplier": 0.0"#);
    assert_eq!((difference.old_area.as_str(), difference.first_burst), (HELD_BACK, 2));
    // Voxel (0, 0, 0) of the area fires in the 34 bursts where the inhibition held it back
    assert_eq!((difference.missing, difference.extra), (0, 34));
    assert_eq!(difference.extra_voxels, vec![[0, 0, 0]]);
}

#[test]
fn control_a_longer_refractory_period_changes_the_timing() {
    let difference = control(r#""_____10c-Y0V2ZXJ5M18=-nx-refrac-i": 2"#, r#""_____10c-Y0V2ZXJ5M18=-nx-refrac-i": 3"#);
    assert_eq!((difference.old_area.as_str(), difference.first_burst), (EVERY_THIRD, 4));
    assert_eq!(difference.missing_voxels, vec![[0, 0, 0]]);
    assert!(difference.missing > 0 && difference.extra > 0);
}

//endregion

//region The circuit of the firing rules

// The old ids of the areas under test, which are the base 64 text of their names
const LIMIT: &str = "Y0xpbWl0X18=";
const LIMIT_AND_SNOOZE: &str = "Y0xpbVNuel8=";
const QUIET_BURSTS: &str = "Y1F1aWV0X18=";
const NEGATIVE_INPUT: &str = "Y05lZ2F0aXY=";
const RULES_HELD_BACK: &str = "Y0hlbGRfX18=";
const LEAK: &str = "Y0xlYWtfX18=";

/// The fires of the circuit worked out by hand from the old rules, by the name of the area. Power fires every burst, from 0 to 200, and
/// every other neuron has input from Power or a helper area one burst after that one fires.
/// - Limit: input every burst from 1. Fires 1 to 3, is paused in 4 (its charge is not carried), so `_111_111_`: 200 bursts less the 50 multiples of 4
/// - Limit and snooze: fires 1, 3 and 5 (rests of 1 do not end the run), then rests 6 to 8 (refractory period 1 and snooze 2). Every 8th burst
///   from 1 starts a run of 3, and 25 runs fit
/// - Two of three bursts (helper of Quiet bursts): limit 2, input every burst, fires in the bursts that are not a multiple of 3: 134
/// - Quiet bursts: input in 2 of every 3 bursts, so it never fires 3 in a row and is never paused: bursts 2, 3, 5, 6 and so on to 200 make 133
/// - Every second, third and fourth burst (helpers): refractory period 1, 2 and 3, from burst 1: 100, 67 and 50
/// - Negative input: +1 in every burst and -5 one burst after each fire of the third helper (bursts 2, 5, 8 and so on). Those sums of -4 are
///   ignored, so it adds up the other 133 bursts to a threshold of 3, and fires every 3rd of them, the 44th in burst 198
/// - Held back: 5 one burst after each fire of the fourth helper (2, 6, 10 ...) and 0.25 after the third (2, 5, 8 ...), a leak of 0.5 and upper
///   limit 3. The 5.25 of burst 2 is over the limit and the charge is kept; it leaks to 2.6 and 1.3 in bursts 3 and 4, inside the window but
///   with no input, so no fire. The 0.25 of burst 5 gives 0.9, the 5 of burst 6 is over the limit again, and the 0.25 of burst 8 finds 1.6, so
///   it fires then, and in 11, and so on 8 + 12k and 11 + 12k up to 200: 17 + 16
/// - Leak: input 1 every 2nd burst (2, 4, ...), threshold 3, leak 0.1: the charge reaches 3.43 in burst 10 (2.9975 in burst 8 is just below),
///   so it fires every 10th burst from 10 to 200: 20
const FIRING_RULES_HAND_WORKED_FIRES: [(&str, usize); 11] = [
    ("Limit", 150),
    ("Limit and snooze", 75),
    ("Two of three bursts", 134),
    ("Quiet bursts", 133),
    ("Every second burst", 100),
    ("Every third burst", 67),
    ("Every fourth burst", 50),
    ("Negative input", 44),
    ("Held back", 33),
    ("Leak", 20),
    ("Brain_Power", 201),
];

#[test]
fn a_circuit_of_the_firing_rules_fires_as_recorded() {
    // 806 fires outside Power
    assert_fires_as_recorded(FIRING_RULES_CIRCUIT, &FIRING_RULES_HAND_WORKED_FIRES, 806);
}

/// Plays the recording of the circuit of the firing rules on its genome after one change, which must make the cores differ first in `area`
fn assert_first_difference(from: &str, to: &str, area: &str, burst: usize) {
    assert_first_difference_in(FIRING_RULES_CIRCUIT, from, to, area, burst);
}

/// Plays the recording of a circuit on its genome after one change, which must make the cores differ first in `area`
fn assert_first_difference_in(circuit: &str, from: &str, to: &str, area: &str, burst: usize) {
    let difference = control_of(circuit, from, to);
    assert_eq!(
        (difference.old_area.as_str(), difference.first_burst),
        (area, burst),
        "{}",
        difference.message("control")
    );
}

#[test]
fn control_no_fire_limit_stops_pausing_a_neuron() {
    assert_first_difference(
        r#""_____10c-Y0xpbWl0X18=-nx-c_fr_c-i": 3"#,
        r#""_____10c-Y0xpbWl0X18=-nx-c_fr_c-i": 0"#,
        LIMIT,
        4,
    );
}

#[test]
fn control_no_snooze_ends_the_pause_early() {
    assert_first_difference(
        r#""_____10c-Y0xpbVNuel8=-nx-snooze-i": 2"#,
        r#""_____10c-Y0xpbVNuel8=-nx-snooze-i": 0"#,
        LIMIT_AND_SNOOZE,
        7,
    );
}

#[test]
fn control_a_fire_limit_of_one_pauses_a_neuron_that_had_quiet_bursts() {
    assert_first_difference(
        r#""_____10c-Y1F1aWV0X18=-nx-c_fr_c-i": 3"#,
        r#""_____10c-Y1F1aWV0X18=-nx-c_fr_c-i": 1"#,
        QUIET_BURSTS,
        3,
    );
}

#[test]
fn control_without_accumulation_a_negative_sum_is_not_ignored() {
    assert_first_difference(
        r#""_____10c-Y05lZ2F0aXY=-nx-mp_acc-b": true"#,
        r#""_____10c-Y05lZ2F0aXY=-nx-mp_acc-b": false"#,
        NEGATIVE_INPUT,
        4,
    );
}

#[test]
fn control_without_an_upper_limit_a_neuron_fires_on_the_strong_input() {
    assert_first_difference(
        r#""_____10c-Y0hlbGRfX18=-nx-fthlim-f": 3.0"#,
        r#""_____10c-Y0hlbGRfX18=-nx-fthlim-f": 0.0"#,
        RULES_HELD_BACK,
        2,
    );
}

#[test]
fn control_without_a_leak_the_charge_reaches_the_threshold_sooner() {
    assert_first_difference(
        r#""_____10c-Y0xlYWtfX18=-nx-leak_c-f": 0.1"#,
        r#""_____10c-Y0xlYWtfX18=-nx-leak_c-f": 0.0"#,
        LEAK,
        6,
    );
}

//endregion

//region The circuit of the core areas

// The old ids of the core areas under test, which are the base 64 text of their names
const DEATH: &str = "X19fZGVhdGg=";
const PLEASURE: &str = "X19fcGxlYXM=";

/// The fires of the circuit worked out by hand from the old rules, by the name of the area. Power fires every burst, from 0 to 200. The
/// core areas have input like any other area and nothing else happens when one fires, so every number follows from the settings.
/// - Every second burst (helper): refractory period 1, bursts 1, 3 and so on to 199: 100
/// - Death: input 1 from the helper in bursts 2, 4 and so on, threshold 3, leak 0.1, as Leak above: every 10th burst from 10 to 200: 20
/// - Fear: one burst after Death, 11 to 191: 19
/// - Fatigue: input every burst from 1, refractory period 2: 1, 4 and so on to 199: 67
/// - Pain: one burst after Fatigue, 2 to 200: 67. Hope: one after Pain, 3 to 198: 66. After hope: its 6 neurons one after Hope: 66 * 6
/// - Held back by pain: 6 neurons with 1 from Power in the 200 bursts from 1, and -1 in the 66 bursts after Pain: 134 * 6
/// - Pleasure: input every burst from 1, a limit of 3 fires in a row: 200 bursts less the 50 multiples of 4
/// - Shared by six: the 6 of Pleasure is split between 6 neurons, each just reaching its threshold of 1: 150 * 6
const CORE_AREAS_HAND_WORKED_FIRES: [(&str, usize); 11] = [
    ("Every second burst", 100),
    ("Death", 20),
    ("Fear", 19),
    ("Fatigue", 67),
    ("Pain", 67),
    ("Hope", 66),
    ("After hope", 396),
    ("Held back by pain", 804),
    ("Pleasure", 150),
    ("Shared by six", 900),
    ("Brain_Power", 201),
];

#[test]
fn a_circuit_of_the_core_areas_fires_as_recorded() {
    // 2589 fires outside Power
    assert_fires_as_recorded(CORE_AREAS_CIRCUIT, &CORE_AREAS_HAND_WORKED_FIRES, 2589);
}

#[test]
fn control_a_higher_threshold_of_death_loses_its_first_fire() {
    assert_first_difference_in(
        CORE_AREAS_CIRCUIT,
        r#""_____10c-X19fZGVhdGg=-nx-fire_t-f": 3.0"#,
        r#""_____10c-X19fZGVhdGg=-nx-fire_t-f": 300.0"#,
        DEATH,
        10,
    );
}

#[test]
fn control_no_fire_limit_stops_pausing_pleasure() {
    assert_first_difference_in(
        CORE_AREAS_CIRCUIT,
        r#""_____10c-X19fcGxlYXM=-nx-c_fr_c-i": 3"#,
        r#""_____10c-X19fcGxlYXM=-nx-c_fr_c-i": 0"#,
        PLEASURE,
        4,
    );
}

//endregion

//region The player, without the reference set

/// The circuit with Power's strength to both areas at 0, so nothing in it fires but Power
fn quiet_circuit() -> Migrated {
    let (genome, _) = read_circuit(FIRST_CIRCUIT);
    let genome = change_once(
        &genome,
        r#""postSynapticCurrent_multiplier": 2.0"#,
        r#""postSynapticCurrent_multiplier": 0.0"#,
    );
    let genome = change_once(
        &genome,
        r#""postSynapticCurrent_multiplier": 0.5"#,
        r#""postSynapticCurrent_multiplier": 0.0"#,
    );
    migrate_genome(genome.as_bytes()).unwrap_or_else(|error| panic!("player: cannot convert the quiet circuit: {error}"))
}

fn input(old_area: &str, burst: usize, voxel: [usize; 3]) -> RecordedInput {
    RecordedInput {
        old_area: old_area.to_string(),
        burst,
        voxel,
        potential: 2.0,
    }
}

fn fire(burst: usize, old_area: &str, voxel: [usize; 3]) -> RecordedFire {
    RecordedFire {
        burst,
        old_area: old_area.to_string(),
        voxel,
    }
}

#[test]
fn the_player_gives_input_in_the_burst_it_is_due() {
    // The area needs 2 and gets 2. Each of its neurons has two connections, so the held back area
    // gets 1 from it, which is its threshold, one burst later. The area of both needs 2 and gets 1
    let migrated = quiet_circuit();
    let compared: BTreeSet<String> = [EVERY_SECOND, BOTH, HELD_BACK].iter().map(|id| id.to_string()).collect();
    let inputs = [
        input(EVERY_SECOND, 2, [1, 0, 0]),
        input(EVERY_SECOND, 5, [2, 1, 0]),
        input(EVERY_SECOND, 5, [0, 1, 0]),
    ];
    let fires = play("player", migrated, &inputs, &compared, 8);
    let expected: BTreeSet<RecordedFire> = [
        fire(2, EVERY_SECOND, [1, 0, 0]),
        fire(3, HELD_BACK, [1, 0, 0]),
        fire(5, EVERY_SECOND, [2, 1, 0]),
        fire(5, EVERY_SECOND, [0, 1, 0]),
        fire(6, HELD_BACK, [2, 1, 0]),
        fire(6, HELD_BACK, [0, 1, 0]),
    ]
    .into_iter()
    .collect();
    assert_eq!(fires, expected);
}

#[test]
fn the_player_refuses_input_before_burst_two() {
    for burst in [0, 1] {
        let mut brain = brain::load(quiet_circuit()).expect("the quiet circuit loads");
        let areas_in_genome = brain.change_counter as usize;
        let inputs = [input(EVERY_SECOND, 2, [0, 0, 0]), input(EVERY_SECOND, burst, [1, 0, 0])];
        let refused = player::add_player(&mut brain.engine, &inputs, &brain.areas, areas_in_genome).expect_err("an input before burst 2 is refused");
        assert!(
            refused.contains(&format!("due in burst {burst}")) && refused.contains("burst 1 at the earliest"),
            "the message says why: {refused}"
        );
    }
}

//endregion

//region Memory areas

/// The recordings that hold memory fires, by the name of their folder in `recordings/`
const MEMORY_RECORDINGS: [&str; 2] = ["mnist", "snap7"];

#[test]
#[ignore = "needs the reference set, a folder outside the repository: set FEAGI_REFERENCE_SET to it"]
fn the_memory_part_of_real_genomes_fires_as_recorded() {
    let set = std::env::var("FEAGI_REFERENCE_SET").expect("FEAGI_REFERENCE_SET must name the folder of the reference set");
    for name in MEMORY_RECORDINGS {
        memory_part::prove(Path::new(&set), name);
    }
}

/// Every genome of a list: converted, saved, read back, saved again, loaded and run for 100 bursts.
/// `FEAGI_GENOME_LIST` is a file with one path per line, relative to `FEAGI_GENOME_ROOT`. One line of JSON per
/// genome goes to the output. Run with `--test-threads=1`
#[test]
#[ignore = "needs a list of old genomes: set FEAGI_GENOME_LIST and FEAGI_GENOME_ROOT"]
fn genomes_with_memory_load() {
    let list = std::env::var("FEAGI_GENOME_LIST").expect("FEAGI_GENOME_LIST must name the file with the list of genomes");
    let root = std::env::var("FEAGI_GENOME_ROOT").expect("FEAGI_GENOME_ROOT must name the folder the paths are relative to");
    let failures = all_genomes::run_list(Path::new(&list), Path::new(&root));
    assert_eq!(failures, 0, "{failures} genomes failed");
}

/// A small old genome: a source of three voxels, a memory area (depth 1) fed by it, and no twin in the
/// file, so the converter makes one
fn memory_genome() -> crate::feagi_migrator::input::GenomeV7 {
    const SOURCE: &str = "Y1NvdXJjZV8=";
    const MEMORY: &str = "bU1lbW9yeV8=";
    let source = serde_json::json!({
        "cortical_name": "Source", "block_boundaries": [3, 1, 1], "per_voxel_neuron_cnt": 1,
        "firing_threshold": 1.0, "refractory_period": 0, "leak_coefficient": 0.0, "neuron_excitability": 1.0,
        "postsynaptic_current": 1.0, "mp_charge_accumulation": false, "consecutive_fire_cnt_max": 0, "snooze_length": 0,
        "cortical_mapping_dst": {MEMORY: [{"morphology_id": "episodic_memory", "postSynapticCurrent_multiplier": 1.0, "synaptic_delay_bursts": 1}]}
    });
    let memory = serde_json::json!({
        "cortical_name": "Memory", "block_boundaries": [1, 1, 1], "per_voxel_neuron_cnt": 1, "is_mem_type": true,
        "temporal_depth": 1, "init_lifespan": 9, "longterm_mem_threshold": 100, "lifespan_growth_rate": 1.0, "cortical_mapping_dst": {}
    });
    serde_json::from_value(serde_json::json!({
        "genome_id": "memory test", "genome_title": "Memory test", "genome_schema_version": 7,
        "blueprint": {SOURCE: source, MEMORY: memory}, "brain_regions": {}, "neuron_morphologies": {},
        "physiology": {"simulation_timestep": 0.05}
    }))
    .expect("a version 7 genome")
}

/// From a file to a fire: converted, saved, read back, loaded through the genome manager. The source
/// fires in burst `t`, the memory area in `t + 2`, the twin the converter made in `t + 3`, the same neurons
#[test]
fn a_converted_memory_area_fires_two_bursts_after_its_source_and_its_twin_three() {
    let migrated = memory_part::convert_through_file(&memory_genome());
    assert_eq!(migrated.memory_inputs.len(), 1);
    assert!(migrated.memory_inputs[0].twin_made);
    let twin = migrated.memory_inputs[0].twin.clone().expect("the twin the converter made");
    let (source, memory) = ("Y1NvdXJjZV8=".to_string(), "bU1lbW9yeV8=".to_string());
    let compared: BTreeSet<String> = [source.clone(), memory.clone(), twin.clone()].into_iter().collect();
    let inputs = [input(&source, 4, [0, 0, 0]), input(&source, 4, [2, 0, 0])];
    let fires = play("memory", migrated, &inputs, &compared, 12);
    let expected: BTreeSet<RecordedFire> = [
        fire(4, &source, [0, 0, 0]),
        fire(4, &source, [2, 0, 0]),
        fire(6, &memory, [0, 0, 0]),
        fire(7, &twin, [0, 0, 0]),
        fire(7, &twin, [2, 0, 0]),
    ]
    .into_iter()
    .collect();
    assert_eq!(fires, expected);
}

//endregion
