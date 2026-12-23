//! The old `memory-window` traces: does a window of bursts give a new pattern, a seen one, or none
#[path = "memory_support/mod.rs"]
mod support;

use burst_cpu::neuron_model_dynamics::feagi_legacy_memory::pattern::{PatternWindow, PatternWindowPosition};
use connectome_basis::neuron_models::neuron_models::feagi_legacy_memory::pattern::PatternId;
use serde::Deserialize;
use support::burst_of;

const A_NEURONS: [u32; 2] = [1, 2];
const B_NEURONS: [u32; 2] = [3, 4];

#[derive(Deserialize)]
struct Settings {
    temporal_depth: u32,
    inputs: Vec<String>,
}

#[derive(Deserialize)]
struct Row {
    input: String,
    outcome: String,
    pattern: Option<u32>,
    memories: usize,
}

#[derive(Deserialize)]
struct Trace {
    name: String,
    settings: Settings,
    rows: Vec<Row>,
}

#[derive(Deserialize)]
struct Golden {
    traces: Vec<Trace>,
}

fn load() -> Golden {
    serde_json::from_str(include_str!("memory_traces/memory_window.json")).expect("the trace file")
}

/// What one run gives per row: outcome, pattern number (in order of first appearance), number of patterns known
type Result = Vec<(String, Option<u32>, usize)>;

fn run(depth: usize, inputs: &[String]) -> Result {
    let mut ring = vec![0u64; depth];
    let mut position = PatternWindowPosition::default();
    let mut window = PatternWindow::new(&mut ring, &mut position);
    // The area has been running quietly: `depth` silent bursts first, as in the old test
    for _ in 0..depth {
        assert!(window.push(burst_of(&[])).is_none());
    }
    let mut seen: Vec<PatternId> = Vec::new();
    let mut rows = Vec::new();
    for input in inputs {
        let neurons: &[u32] = match input.as_str() {
            "A" => &A_NEURONS,
            "B" => &B_NEURONS,
            "quiet" => &[],
            other => panic!("unknown input {other}"),
        };
        let (outcome, number) = match window.push(burst_of(neurons)) {
            None => ("none", None),
            Some(pattern) => match seen.iter().position(|known| *known == pattern) {
                Some(place) => ("seen", Some(place as u32)),
                None => {
                    seen.push(pattern);
                    ("new", Some(seen.len() as u32 - 1))
                }
            },
        };
        rows.push((outcome.to_string(), number, seen.len()));
    }
    rows
}

fn differences(trace: &Trace, got: &Result) -> usize {
    assert_eq!(trace.rows.len(), got.len());
    trace
        .rows
        .iter()
        .zip(got)
        .filter(|(row, (outcome, pattern, memories))| row.outcome != *outcome || row.pattern != *pattern || row.memories != *memories)
        .count()
}

#[test]
fn all_window_traces_match() {
    let golden = load();
    let mut rows = 0;
    for trace in &golden.traces {
        let got = run(trace.settings.temporal_depth as usize, &trace.settings.inputs);
        assert_eq!(differences(trace, &got), 0, "trace {}", trace.name);
        assert!(trace.rows.iter().zip(&trace.settings.inputs).all(|(row, input)| &row.input == input));
        rows += got.len();
    }
    assert_eq!(golden.traces.len(), 8);
    println!("window traces: {} traces, {rows} rows, 0 differences", golden.traces.len());
}

#[test]
fn a_different_depth_is_found_as_a_difference() {
    let golden = load();
    let trace = golden.traces.iter().find(|trace| trace.name == "depth2_abab").expect("trace");
    let got = run(1, &trace.settings.inputs);
    assert!(differences(trace, &got) > 0);
}
