// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

//! A bounded stimulus schedule driven by a real, running burst loop: the held voxel lands on
//! every burst of the window with the requested potential, and nothing outside it. Schedules are
//! indexed by burst, so the result must not depend on the burst rate. Also covers the clear on
//! engine stop.

use feagi_npu_burst_engine::backend::CPUBackend;
use feagi_npu_burst_engine::stimulus_schedule::{
    NewStimulusSchedule, RepeatEnd, ScheduledStimulus, StimulusScheduleLimits,
};
use feagi_npu_burst_engine::{
    BurstLoopRunner, DynamicNPU, MotorPublisher, RawFireQueueSnapshot, RustNPU, TracingMutex,
    VisualizationPublisher,
};
use feagi_npu_runtime::StdRuntime;
use feagi_structures::genomic::cortical_area::{CoreCorticalType, CorticalID};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct NoViz;
impl VisualizationPublisher for NoViz {
    fn publish_raw_fire_queue_for_agent(
        &self,
        _agent_id: &str,
        _fire_data: RawFireQueueSnapshot,
    ) -> Result<(), String> {
        Ok(())
    }
}

struct NoMotor;
impl MotorPublisher for NoMotor {
    fn publish_motor(&self, _agent_id: &str, _data: &[u8]) -> Result<(), String> {
        Ok(())
    }
}

/// Cortical index of the stimulated area.
const STIM_IDX: u32 = 10;
/// Fire-ledger window, large enough to keep every burst of a test run.
const LEDGER_WINDOW: usize = 4096;
/// Upper bound on how long a test waits for the loop to reach a burst count.
const WAIT_LIMIT: Duration = Duration::from_secs(30);

fn limits() -> StimulusScheduleLimits {
    StimulusScheduleLimits {
        max_schedules: 8,
        max_voxels_per_schedule: 16,
    }
}

/// An NPU with one stimulated neuron whose own dynamics never fire it, tracked in the fire
/// ledger with membrane-potential archival.
fn build_npu() -> (
    Arc<TracingMutex<DynamicNPU>>,
    CorticalID,
    feagi_npu_neural::types::NeuronId,
) {
    let mut npu = RustNPU::new(StdRuntime, CPUBackend::new(), 256, 1024, 16).unwrap();
    let area = CorticalID::try_from_bytes(b"cstm0e2e").unwrap();
    npu.register_cortical_area(0, CoreCorticalType::Death.to_cortical_id().as_base_64());
    npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());
    npu.register_cortical_area(STIM_IDX, area.as_base_64());
    let nid = npu
        .add_neuron(
            1000.0,
            f32::MAX,
            0.0,
            0.0,
            0.0,
            0,
            0,
            0.0,
            0,
            0,
            false,
            STIM_IDX,
            0,
            0,
            0,
        )
        .unwrap();
    npu.configure_fire_ledger_window(STIM_IDX, LEDGER_WINDOW)
        .unwrap();
    npu.enable_fire_ledger_mp_archival(STIM_IDX).unwrap();
    (
        Arc::new(TracingMutex::new(
            DynamicNPU::F32(npu),
            "stimulus-engine-npu",
        )),
        area,
        nid,
    )
}

fn wait_for_burst(runner: &BurstLoopRunner, target: u64) {
    let start = Instant::now();
    while runner.get_burst_count() < target {
        assert!(
            start.elapsed() < WAIT_LIMIT,
            "burst loop reached only {} of {target} bursts",
            runner.get_burst_count()
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Hold one voxel for `window` bursts starting at burst `start` at `hz` and check every burst of
/// the window, and only those, fired it with `potential`. A `start` above 1 is a delayed hold.
fn run_held_voxel(hz: f64, start: u64, window: u64, potential: f32) {
    let (npu, area, nid) = build_npu();
    let mut runner = BurstLoopRunner::new::<NoViz, NoMotor>(Arc::clone(&npu), None, None, hz);
    let store = runner.stimulus_schedules();
    // Registered before the loop starts: the first burst to run is burst 1, so `start` is the
    // absolute burst a delay of `start - 1` bursts resolves to.
    let added = store
        .add_schedule(
            NewStimulusSchedule {
                entries: vec![ScheduledStimulus {
                    burst: start,
                    areas: vec![(area, vec![(0, 0, 0, potential)])],
                }],
                repeat_period: Some(1),
                repeat_end: Some(RepeatEnd::ForBursts(window)),
                label: Some("held".to_string()),
            },
            &limits(),
        )
        .unwrap();
    assert_eq!(added.start_burst, start);
    assert_eq!(added.repeat_until_burst, Some(start + window - 1));

    runner.start().unwrap();
    // Run well past the window so an extra burst would show up.
    let total = start + window + 40;
    wait_for_burst(&runner, total);
    runner.stop_strict().unwrap();

    let ran = runner.get_burst_count();
    let guard = npu.lock().unwrap();
    let frames = guard
        .get_fire_ledger_recent_frames(STIM_IDX, LEDGER_WINDOW)
        .unwrap();
    let fired: Vec<u64> = frames
        .iter()
        .filter(|(_, bitmap)| bitmap.contains(nid.0))
        .map(|(burst, _)| *burst)
        .collect();
    let last = start + window - 1;
    let expected: Vec<u64> = (start..=last).collect();
    assert_eq!(
        fired, expected,
        "{hz} Hz: voxel must fire on every burst {start}..={last}, none before, none after \
         (ran {ran} bursts)"
    );

    let mp = guard
        .get_fire_ledger_dense_window_mp(STIM_IDX, last, window as usize)
        .unwrap();
    assert_eq!(mp.len() as u64, window);
    for (burst, per_neuron) in &mp {
        assert_eq!(
            per_neuron.get(&nid.0),
            Some(&potential),
            "{hz} Hz: burst {burst} fired with the wrong potential"
        );
    }
    assert!(store.list().is_empty(), "stop leaves no schedule behind");
}

#[test]
fn held_voxel_lands_on_every_burst_at_200_hz() {
    run_held_voxel(200.0, 1, 60, 7.5);
}

#[test]
fn delayed_held_voxel_first_fires_on_its_start_burst_at_200_hz() {
    run_held_voxel(200.0, 41, 30, 7.5);
}

#[test]
fn held_voxel_lands_on_every_burst_at_1000_hz() {
    run_held_voxel(1000.0, 1, 300, 0.25);
}

#[test]
fn delayed_held_voxel_first_fires_on_its_start_burst_at_1000_hz() {
    run_held_voxel(1000.0, 201, 150, 0.25);
}

#[test]
fn stopping_the_engine_clears_pending_schedules() {
    let (npu, area, _nid) = build_npu();
    let mut runner = BurstLoopRunner::new::<NoViz, NoMotor>(npu, None, None, 200.0);
    let store = runner.stimulus_schedules();
    let voxel = |burst: u64| ScheduledStimulus {
        burst,
        areas: vec![(area, vec![(0, 0, 0, 1.0)])],
    };
    // One repeat until cancelled and one far-future one-shot: both are pending at stop.
    store
        .add_schedule(
            NewStimulusSchedule {
                entries: vec![voxel(1)],
                repeat_period: Some(1),
                repeat_end: None,
                label: None,
            },
            &limits(),
        )
        .unwrap();
    store
        .add_schedule(
            NewStimulusSchedule {
                entries: vec![voxel(1_000_000)],
                repeat_period: None,
                repeat_end: None,
                label: None,
            },
            &limits(),
        )
        .unwrap();
    // A delayed bounded hold that is still pending (starts far in the future) at stop.
    store
        .add_schedule(
            NewStimulusSchedule {
                entries: vec![voxel(2_000_000)],
                repeat_period: Some(1),
                repeat_end: Some(RepeatEnd::ForBursts(50)),
                label: Some("pending".to_string()),
            },
            &limits(),
        )
        .unwrap();
    runner.start().unwrap();
    wait_for_burst(&runner, 5);
    assert_eq!(store.list().len(), 3, "schedules are live while running");
    assert!(store
        .list()
        .iter()
        .any(|s| s.label.as_deref() == Some("pending") && s.next_burst == Some(2_000_000)));
    runner.stop_strict().unwrap();
    assert!(store.list().is_empty(), "engine stop clears every schedule");
}
