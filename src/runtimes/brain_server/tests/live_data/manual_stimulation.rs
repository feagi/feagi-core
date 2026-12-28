//! Voxels stimulated by hand, through `POST /v1/agent/manual_stimulation`

use super::slow_genome_manager::Stand;
use super::stimulation::{next_input, stimulated_layout, StimulatedBrain};
use super::*;
use crate::basis::neurons::CorticalAreaNeuronLocalIndex;
use crate::basis::parallelism::feagi_channel::base_channels::base_channels::FeagiChannelTransmitter;
use crate::basis::parallelism::feagi_channel::recycling::Recyclable;
use crate::basis::prelude::QuantizedUnsignedIntegerTrait;
use crate::feagi_connectome::connectome_basis::neuron_models::model_basis::wrapped_indexing::EngineCorticalIndex;
use crate::feagi_connectome::connectome_burst::burst_basis::neuron_io::{BurstInputArea, NeuronSignal};
use crate::feagi_genome::basis::cortical_area::cortical_identifiers::CorticalIdentifier;
use crate::feagi_genome::genome_worker::genome_server::unit_areas::{FoundStimulatedArea, UnitAreasAnswer, UnitAreasAnswerKind, UnitAreasQuestionKind};
use crate::feagi_agent_loop::frames::BrainState;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::sync::mpsc::{channel, Receiver};

const PATH: &str = "/v1/agent/manual_stimulation";

/// More than a click takes until the servo hears of it, so that a second fire would be seen too
const BURSTS_AFTER_CALL: u32 = 12;

pub(super) fn call(address: SocketAddr, path: &str, body: &Value) -> (u16, Value) {
    let mut stream = TcpStream::connect(address).expect("the server accepts connections");
    let body = if body.is_null() { String::new() } else { body.to_string() };
    write!(
        stream,
        "POST {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let status = response.split(' ').nth(1).and_then(|code| code.parse().ok()).expect("a status line");
    let text = response.split_once("\r\n\r\n").map_or("", |(_, body)| body.trim());
    (status, serde_json::from_str(text).unwrap_or_else(|_| json!(text)))
}

fn id_text(id: CorticalIdBytes) -> String {
    CorticalIdentifier::try_from_bytes(id).unwrap().to_base_64().as_str().to_string()
}

/// Reads every burst the servo hears of as it comes. Frames that wait for too long are dropped, and would look like a lost click
struct Watcher {
    seen: Receiver<(u32, BrainState, Vec<u32>)>,
    /// The last burst read
    last: u32,
}

impl Watcher {
    fn start(address: SocketAddr) -> Self {
        let connection = connection(address, "watches", &[count_motor()]).unwrap();
        let (sender, seen) = channel();
        std::thread::spawn(move || loop {
            let frame = connection.read_next(|header, mut areas| {
                let fired = areas.next().map(|area| area.voxels().map(|(place, _)| place).collect());
                (header.burst, header.state, fired.unwrap_or_default())
            });
            match frame {
                Ok(Some(frame)) => {
                    if sender.send(frame).is_err() {
                        return connection.close();
                    }
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(1)),
                Err(_) => return,
            }
        });
        let last = seen.recv_timeout(LIMIT).expect("a burst").0;
        Self { seen, last }
    }

    /// The next frame, of a wait that began at `start`. Frames keep coming while the brain is paused, so the whole wait has a limit
    fn next_frame(&self, start: Instant) -> (u32, BrainState, Vec<u32>) {
        let frame = self.seen.recv_timeout(LIMIT).expect("a burst or a pause");
        let paused = frame.1 == BrainState::Paused;
        assert!(
            start.elapsed() < LIMIT,
            "still waiting after {LIMIT:?}: paused {paused}, burst {}, last burst that ran {}",
            frame.0,
            self.last
        );
        frame
    }

    /// The bursts in which the servo's target fired, of those until now and the next few
    fn fired(&mut self, bursts_from_now: u32) -> Vec<u32> {
        let mut fired = Vec::new();
        let mut left = None;
        let start = Instant::now();
        while left != Some(0) {
            // Whatever waits is from before now
            let (burst, state, voxels) = match self.seen.try_recv() {
                Ok(frame) => frame,
                Err(_) => {
                    left = left.or(Some(bursts_from_now));
                    if left == Some(0) {
                        break;
                    }
                    self.next_frame(start)
                }
            };
            if state != BrainState::Running {
                continue;
            }
            assert_eq!(burst, self.last.wrapping_add(1), "a burst was not heard of");
            self.last = burst;
            left = left.map(|left| left - 1);
            if !voxels.is_empty() {
                assert_eq!(voxels, [DEPTH - 1]);
                fired.push(burst);
            }
        }
        fired
    }

    /// Reads until bursts are paused, and the target must not fire until then
    fn wait_for_pause(&mut self) {
        let start = Instant::now();
        loop {
            let (burst, state, voxels) = self.next_frame(start);
            if state == BrainState::Paused {
                // A burst that was computed as FEAGI was paused comes without motor values, and isn't heard of
                self.last = burst;
                return;
            }
            self.last = burst;
            assert!(voxels.is_empty());
        }
    }
}

#[test]
fn a_click_fires_once_whatever_the_neuron_holds() {
    let brain = StimulatedBrain::start();
    let mut watcher = Watcher::start(brain.address);
    let pain = id_text(brain.pain);
    // As Brain Visualizer and Studio send it, then with too little charge to fire by itself
    let click = json!({"stimulation_payload": {&pain: [[0, 0, 0]]}});
    let weak = |mode: &str| json!({"stimulation_payload": {&pain: [[0, 0, 0]]}, "mode": mode, "potential": 0.5});
    let bodies = [
        (click, 1),
        (weak("force_fire"), 1),
        (weak("candidate"), 0),
        (weak("force_fire"), 1),
        (json!({"stimulation_payload": {&pain: [[0, 0, 0]]}, "mode": "candidate"}), 1),
    ];
    for (body, times) in &bodies {
        assert!(watcher.fired(0).is_empty());
        let start = Instant::now();
        let (status, reply) = call(brain.rest_address, PATH, body);
        assert_eq!((status, &reply["success"]), (200, &json!(true)), "{reply}");
        assert_eq!(reply["mode"], *body.get("mode").unwrap_or(&json!("force_fire")));
        assert_eq!(reply["applied_potential"], *body.get("potential").unwrap_or(&json!(100.0)));
        let took = start.elapsed();
        let fired = watcher.fired(BURSTS_AFTER_CALL);
        println!("the call took {took:?}, fired in {fired:?}: {body}");
        assert_eq!(fired.len(), *times, "{body}");
    }
    stop_brain(brain.worker);
}

#[test]
fn what_does_not_exist_is_counted_and_the_rest_fires() {
    let brain = StimulatedBrain::start();
    let mut watcher = Watcher::start(brain.address);
    let [pain, power, memory, hope] = [brain.pain, brain.power, brain.memory, *b"___hope_"].map(id_text);
    let body = json!({"stimulation_payload": {
        &pain: [[0, 0, 0], [0, 0, 0], [1, 0, 0], [0, 0, -1], [0, 0]],
        &power: [[0, 0, 0]],
        &memory: [[0, 0, 0]],
        &hope: [[0, 0, 0]],
        "no ID": [[0, 0, 0], [1, 1, 1]],
    }});
    let (status, reply) = call(brain.rest_address, PATH, &body);
    println!("{reply}");
    assert_eq!(status, 200);
    let count = |name: &str| reply[name].as_u64().unwrap();
    assert_eq!(reply["success"], json!(false));
    assert_eq!((count("requested_coordinates"), count("matched_coordinates")), (10, 2));
    assert_eq!(
        (count("total_coordinates"), count("unique_neuron_ids"), count("coordinates_not_found")),
        (1, 1, 3)
    );
    assert_eq!(count("successful_areas"), 1);
    let failed = reply["failed_areas"].as_array().unwrap();
    let error = reply["error"].as_str().unwrap();
    assert_eq!(failed.len(), 4);
    for (area, reason) in [
        (hope.as_str(), "does not exist"),
        ("no ID", "does not exist"),
        (&memory, "is a memory area, which can't be stimulated"),
        (&power, "is Power, which can't be stimulated, as it fires in every burst"),
    ] {
        assert!(failed.contains(&json!(area)), "{area}");
        assert!(error.contains(&format!("Cortical area {area} {reason}.")), "{error}");
    }
    assert!(error.ends_with("Voxels that don't exist: 3."), "{error}");
    assert_eq!(watcher.fired(BURSTS_AFTER_CALL).len(), 1);

    // Nothing at all is not an error, as in the old core
    let (status, reply) = call(brain.rest_address, PATH, &json!({"stimulation_payload": {}}));
    assert_eq!((status, &reply["success"], &reply["error"]), (200, &json!(true), &Value::Null));
    stop_brain(brain.worker);
}

#[test]
fn a_wrong_mode_or_potential_is_refused() {
    let brain = StimulatedBrain::start();
    let pain = id_text(brain.pain);
    let stimulate = |name: &str, value: Value| {
        call(
            brain.rest_address,
            PATH,
            &json!({"stimulation_payload": {&pain: [[0, 0, 0]]}, name: value}),
        )
    };
    for (name, value) in [
        ("mode", json!("Force_Fire")),
        ("mode", json!("")),
        ("potential", json!(0.0)),
        ("potential", json!(-1.0)),
        ("potential", json!(1e300)),
        ("potential", json!("100")),
    ] {
        let (status, reply) = stimulate(name, value.clone());
        println!("{name} {value}: {status} {reply}");
        assert_eq!(status, 400, "{name} {value}: {reply}");
    }
    stop_brain(brain.worker);
}

#[test]
fn a_click_during_a_pause_fires_in_the_first_burst_after_it() {
    let brain = StimulatedBrain::start();
    let mut watcher = Watcher::start(brain.address);
    let click = json!({"stimulation_payload": {id_text(brain.pain): [[0, 0, 0]]}});
    for wait in [Duration::ZERO, Duration::from_millis(500)] {
        assert_eq!(call(brain.rest_address, "/v1/burst_engine/hold", &Value::Null).0, 200);
        watcher.wait_for_pause();
        let before = watcher.last;
        for _ in 0..2 {
            assert_eq!(call(brain.rest_address, PATH, &click).1["success"], json!(true));
            std::thread::sleep(wait);
        }
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!(call(brain.rest_address, "/v1/burst_engine/resume", &Value::Null).0, 200);
        let fired = watcher.fired(BURSTS_AFTER_CALL);
        println!("clicked twice {wait:?} apart in a pause: fired in {fired:?}, the last burst before it was {before}");
        assert_eq!(fired, [before.wrapping_add(1 + DELAY)]);
    }
    stop_brain(brain.worker);
}

#[test]
fn many_clicks_in_a_row_all_succeed_beside_an_agent_that_registers() {
    const CLICKS: usize = 300;
    let brain = StimulatedBrain::start();
    let click = json!({"stimulation_payload": {id_text(brain.pain): [[0, 0, 0]]}});
    let address = brain.address;
    let registering = std::thread::spawn(move || {
        for _ in 0..5 {
            connection(address, "comes and goes", &[count_motor()]).unwrap().close();
        }
    });
    let start = Instant::now();
    for _ in 0..CLICKS {
        let (status, reply) = call(brain.rest_address, PATH, &click);
        assert_eq!((status, &reply["success"]), (200, &json!(true)), "{reply}");
    }
    println!("{CLICKS} calls took {:?}", start.elapsed());
    registering.join().unwrap();
    stop_brain(brain.worker);
}

//region With the test in place of the genome manager and the burst loop

fn forced(neuron: usize) -> UnitAreasAnswer<Fiq> {
    let mut answer = UnitAreasAnswer::new_for_recycler();
    answer.kind = UnitAreasAnswerKind::Stimulate;
    answer.stimuli.areas.push(BurstInputArea {
        area: EngineCorticalIndex::quant_from_usize_unchecked(0),
        number_signals: 1,
        is_held_for_a_burst: false,
        is_forced: true,
    });
    answer.stimuli.signals.push(NeuronSignal {
        neuron: CorticalAreaNeuronLocalIndex::quant_from_usize_unchecked(neuron),
        potential: 100.0,
    });
    answer
}

#[test]
fn a_click_is_passed_on_at_once_without_any_agent() {
    let stand = Stand::start(4);
    // Until the worker sleeps for longer, as nothing comes
    std::thread::sleep(Duration::from_millis(50));
    for neuron in 0..20 {
        let start = Instant::now();
        FeagiChannelTransmitter::try_send(&stand.answers, forced(neuron)).ok().unwrap();
        let input = next_input(&stand).expect("it is passed on");
        let waited = start.elapsed();
        assert_eq!((input.areas.len(), input.areas[0].is_forced), (1, true));
        assert_eq!(input.signals[0].neuron.quant_to_usize(), neuron);
        assert!(waited < Duration::from_millis(100), "{waited:?}");
    }
    // Once each
    assert!(next_input(&stand).is_none());
    stand.stop();
}

#[test]
fn a_click_does_not_end_a_registration_and_is_gone_when_the_areas_changed() {
    let stand = Stand::start(4);
    let address = stand.address;
    let agent = std::thread::spawn(move || stimulating_connection(address, "agent", &[], &[*b"___pain_"]));
    let number = stand.next_of_kind(UnitAreasQuestionKind::Find);
    let mut found = UnitAreasAnswer::new_for_recycler();
    found.number = number;
    found.stimulated_areas.push(FoundStimulatedArea {
        size: [1, 1, 1],
        engine_index: EngineCorticalIndex::quant_from_usize_unchecked(0),
        layout: stimulated_layout(1),
    });
    let mut changed = UnitAreasAnswer::new_for_recycler();
    changed.kind = UnitAreasAnswerKind::AreasChanged;
    for answer in [forced(0), found] {
        FeagiChannelTransmitter::try_send(&stand.answers, answer).ok().unwrap();
    }
    agent.join().unwrap().expect("it is registered").close();
    let input = std::iter::from_fn(|| next_input(&stand)).find(|input| !input.areas.is_empty());
    assert!(input.is_some_and(|input| input.areas[0].is_forced));

    // Right after each other, so mostly in one step of the worker. Then only what came after the change is left
    for answer in [forced(1), changed, forced(2)] {
        FeagiChannelTransmitter::try_send(&stand.answers, answer).ok().unwrap();
    }
    let passed_on: Vec<_> = std::iter::from_fn(|| next_input(&stand))
        .flat_map(|input| input.signals.iter().map(|signal| signal.neuron.quant_to_usize()).collect::<Vec<_>>())
        .collect();
    assert_eq!(passed_on.last(), Some(&2), "{passed_on:?}");
    stand.stop();
}

//endregion
