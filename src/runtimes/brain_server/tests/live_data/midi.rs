//! MIDI: notes and controls of two instruments go into a running brain and come back out

use super::area_locks::Brain;
use super::genome::connected_builder;
use super::*;
use crate::io_units::{CorticalUnitSpawnRequest, MidiControl, MidiControls, MotorUnit, SensorUnit, Unit};
use serde_json::json;

const INSTRUMENTS: usize = 2;
const NOTES: usize = 4;
const BURSTS: u32 = 100;
/// Below what a note or a control fires with
const THRESHOLD: f64 = 0.1;

fn instrument(unit: Unit, group: u16) -> CorticalUnitSpawnRequest {
    CorticalUnitSpawnRequest::new(unit)
        .with_group(group)
        .with_channel_size(0, [NOTES as u32, 1, 1])
        .expect("an instrument can have these notes")
}

type Played = [([f32; NOTES], MidiControls); INSTRUMENTS];

/// Sends what is played and waits until the outputs, which follow the two inputs, give it
fn play(agent: &mut FeagiAgent, played: &Played) {
    let set = |agent: &mut FeagiAgent| {
        for (unit, (notes, controls)) in played.iter().enumerate() {
            agent.set_sensor_midi(unit, 0, notes, controls).unwrap();
        }
    };
    set(agent);
    agent.send_confirmed(LIMIT).unwrap();
    let is_given = |agent: &FeagiAgent| {
        played
            .iter()
            .enumerate()
            .all(|(unit, (notes, controls))| agent.motor_midi(INSTRUMENTS + unit, 0) == Some((notes.as_slice(), controls)))
    };
    // Sent again each time, as a note fires once and a busy computer can read past that burst
    let arrived = (0..BURSTS).any(|_| {
        next_burst(agent);
        let given = is_given(agent);
        set(agent);
        let _ = agent.send();
        given
    });
    assert!(arrived, "{:?} {:?}", agent.motor_midi(2, 0), agent.motor_midi(3, 0));
}

#[test]
fn notes_and_controls_of_two_instruments_come_back_and_are_released_by_silence() {
    let units = [
        instrument(Unit::Sensor(SensorUnit::MidiInput), 0),
        instrument(Unit::Sensor(SensorUnit::MidiInput), 1),
        instrument(Unit::Motor(MotorUnit::MidiOutput), 0),
        instrument(Unit::Motor(MotorUnit::MidiOutput), 1),
    ];
    // Notes to notes and controls to controls of each instrument
    let (builder, areas) = connected_builder(BURSTS_PER_SECOND, &units, &[(0, 4), (1, 5), (2, 6), (3, 7)]);
    let brain = Brain::start_with_genome(GenomeStorageLiteOrFull::Lite(builder.export_as_storage_genome_lite()));
    for area in areas {
        let edit = json!({ "cortical_id": area.to_base_64().as_str(), "neuron_fire_threshold": THRESHOLD });
        let (status, body) = brain.call("PUT", "/v1/cortical_area/cortical_area", edit.to_string());
        assert_eq!(status, 200, "{body}");
    }
    let mut agent = FeagiAgent::new(network(brain.zenoh), test_uuid("midi"), id("midi"), &units, SafeStop::LeftToController).unwrap();
    assert!(matches!(agent.next_event(LIMIT), AgentEvent::Connected { .. }));
    next_burst(&mut agent);

    let mut all = [None; MidiControl::COUNT];
    for control in MidiControl::ALL {
        // Both ends of the depth, which are exact
        all[control.column()] = Some((control.column() % 2) as f32);
    }
    let mut volume = [None; MidiControl::COUNT];
    volume[MidiControl::Volume.column()] = Some(1.0);
    let silence = [([0.0; NOTES], [None; MidiControl::COUNT]); INSTRUMENTS];

    play(&mut agent, &[([0.0, 1.0, 0.0, 0.0], all), ([0.0, 0.0, 0.0, 1.0], volume)]);
    // One instrument falls silent, the other goes on
    play(&mut agent, &[([0.0; NOTES], [None; MidiControl::COUNT]), ([0.0, 0.0, 0.0, 1.0], volume)]);
    play(&mut agent, &silence);
    play(
        &mut agent,
        &[([1.0, 0.0, 0.0, 0.0], [None; MidiControl::COUNT]), ([0.0, 0.0, 1.0, 0.0], all)],
    );

    agent.disconnect();
    brain.stop();
}

/// With automatic creation on, the areas of an instrument that the genome lacks are made at its first registration and
/// used again at the next
#[test]
fn missing_areas_of_instruments_are_made_once_and_used_again() {
    let units = [
        instrument(Unit::Sensor(SensorUnit::MidiInput), 0),
        instrument(Unit::Sensor(SensorUnit::MidiInput), 1),
        instrument(Unit::Motor(MotorUnit::MidiOutput), 0),
        instrument(Unit::Motor(MotorUnit::MidiOutput), 1),
    ];
    let zenoh = free_address();
    let brain = start_brain_that(zenoh, free_address(), sensor_to_motor_genome(BURSTS_PER_SECOND), true);

    let first = connection(zenoh, "first", &units).unwrap();
    let accepted = first.registration();
    let places: Vec<(u8, u8)> = accepted.areas.iter().map(|area| (area.unit, area.area)).collect();
    // Notes and controls of each instrument, and all of them new
    assert_eq!(places, [(0, 0), (0, 1), (1, 0), (1, 1), (2, 0), (2, 1), (3, 0), (3, 1)]);
    let made: Vec<usize> = accepted.created.iter().map(|(place, _)| usize::from(*place)).collect();
    assert_eq!(made, (0..places.len()).collect::<Vec<_>>());
    first.close();

    let again = connection(zenoh, "again", &units).unwrap();
    assert!(again.registration().created.is_empty());
    assert_eq!(again.registration().areas.len(), places.len());
    again.close();
    stop_brain(brain);
}
