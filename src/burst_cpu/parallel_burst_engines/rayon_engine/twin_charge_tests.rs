//! What a twin fires with when a memory area plays into it while it holds charge. `tests/data/twins-that-hold-charge.json` was recorded with
//! the real old core: one twin neuron, what came in, when a memory played into it, and every fire of it with its charge

use super::combined_tests::{add_memory, edit};
use super::kept_charges_tests::{burst, input};
use super::plastic_synapses_tests::{add_area, add_area_with, fire, new_engine, run_burst, Fiq};
use crate::burst_basis::connectome_reshaping::ConnectomeReshapeStepMemoryReplayAdd;
use crate::burst_basis::neuron_io::{BurstEngineNeuronIo, NeuronSignal};
use crate::connectome_basis::neuron_models::neuron_models::feagi_legacy::wrapped::Period;
use crate::basis::neurons::{CorticalAreaNeuronLocalIndex, CorticalAreaNeuronPotential};
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use serde::Deserialize;

#[derive(Deserialize)]
struct Recorded {
    name: String,
    threshold: f32,
    leak: f32,
    rest: f32,
    keeps_charge: bool,
    inputs: Vec<(usize, f32)>,
    replays: Vec<usize>,
    fires: Vec<(usize, f32)>,
}

/// Long enough that both memories are made and nothing plays anymore
const BURSTS_TO_LEARN: usize = 10;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    Replay,
    FromOutside,
}

fn play(recorded: &Recorded) -> Vec<(usize, f32)> {
    play_with(recorded, Way::Replay)
}

/// Plays the input and the replays of a recording, and gives every fire of the twin neuron with its charge
fn play_with(recorded: &Recorded, way: Way) -> Vec<(usize, f32)> {
    let mut engine = new_engine();
    let source = add_area(&mut engine, 2, 1.0);
    let memory = add_memory(&mut engine, source);
    let twin = add_area_with(&mut engine, 2, 1.0, |properties| {
        properties.firing_threshold = CorticalAreaNeuronPotential::new(recorded.threshold);
        properties.leak_coefficient = CorticalAreaNeuronPotential::new(recorded.leak);
        properties.refractory_period = Period::new(recorded.rest);
        properties.is_accumulating_charge = recorded.keeps_charge;
    });
    let replay = ConnectomeReshapeStepMemoryReplayAdd {
        source_index: source,
        memory_index: memory,
        twin_index: twin,
    };
    edit(&mut engine, replay.into());
    // Two memories that both saw neuron 0, so that both together play it twice in a burst
    for seen in [[0].as_slice(), &[0, 1]] {
        for neuron in seen {
            fire(&mut engine, &source, *neuron);
        }
        for _ in 0..BURSTS_TO_LEARN {
            run_burst(&mut engine);
        }
    }

    let last = recorded.fires.iter().chain(&recorded.inputs).map(|(burst, _)| *burst).max().unwrap() + 2;
    let mut fires = vec![];
    for at in 0..=last {
        for (_, potential) in recorded.inputs.iter().filter(|(burst, _)| *burst == at) {
            input(&mut engine, twin, 0, *potential);
        }
        let replays_in = |at: usize| recorded.replays.iter().filter(|burst| **burst == at).count();
        match way {
            // A memory that fires plays in the burst after
            Way::Replay => (0..replays_in(at + 1)).for_each(|number| fire(&mut engine, &memory, number)),
            Way::FromOutside => {
                let signal = NeuronSignal::<Fiq> {
                    neuron: CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(0),
                    potential: 1.0,
                };
                (0..replays_in(at)).for_each(|_| engine.force_neurons_to_fire(twin, &[signal]).unwrap());
            }
        }
        let fired = burst(&mut engine, twin);
        if way == Way::Replay {
            // Only the second memory saw neuron 1, so both memories played if it fires
            assert_eq!(fired.iter().any(|(neuron, _)| *neuron == 1), replays_in(at) == 2);
        }
        fires.extend(fired.into_iter().filter(|(neuron, _)| *neuron == 0).map(|(_, charge)| (at, charge)));
    }
    fires
}

fn recordings() -> Vec<Recorded> {
    serde_json::from_str(include_str!("../../../../crates/feagi-connectome/connectome-burst/burst-cpu/tests/data/twins-that-hold-charge.json")).unwrap()
}

/// What the engine does otherwise than the previous one, which sets a replay beside the neuron: the charge and the input stay, a neuron
/// that they fire anyway fires with them and rests, and a rest waits for a burst. Here a replay takes the place of the charge
fn known_difference(name: &str) -> Option<Vec<(usize, f32)>> {
    Some(match name {
        "left, then the rest of the way" | "input in the same burst" | "twice in a burst" => vec![(3, 1.0)],
        "two bursts in a row" => vec![(3, 1.0), (4, 1.0)],
        "left and input that stay below" => vec![(3, 1.0), (5, 1.5)],
        "input that fires it anyway" | "left and input that fire it anyway" => vec![(3, 1.0), (4, 2.0)],
        "a threshold above 1" | "a threshold above 1 that input reaches" => vec![(3, 1.0), (4, 5.0)],
        "resting" => vec![(2, 1.5), (3, 1.0), (6, 2.0)],
        "keeps nothing, input stays below" => vec![(3, 1.0), (4, 1.0)],
        _ => return None,
    })
}

/// A replay fires a twin with 1, whatever charge the twin holds or gets, and once if it is played twice
#[test]
fn a_replay_fires_a_twin_with_one_whatever_it_holds() {
    for recorded in recordings() {
        // In the previous engine a twin that its input fires anyway does so with its own charge
        if recorded.name.ends_with("fire it anyway") || recorded.name.ends_with("fires it anyway") || recorded.name.ends_with("input reaches") {
            continue;
        }
        let in_replays = |fires: Vec<(usize, f32)>| -> Vec<_> { fires.into_iter().filter(|(burst, _)| recorded.replays.contains(burst)).collect() };
        assert_eq!(in_replays(play(&recorded)), in_replays(recorded.fires.clone()), "{}", recorded.name);
    }
}

#[test]
fn the_bursts_after_a_replay_are_those_recorded_but_for_the_known_differences() {
    for recorded in recordings() {
        let expected = known_difference(&recorded.name).unwrap_or(recorded.fires.clone());
        assert_eq!(play(&recorded), expected, "{}", recorded.name);
    }
}

/// Neurons forced from outside with the same potential do what a replay makes them do
#[test]
fn a_replay_is_the_same_as_forcing_the_neuron_from_outside() {
    for recorded in recordings() {
        assert_eq!(play_with(&recorded, Way::FromOutside), play(&recorded), "{}", recorded.name);
    }
}
