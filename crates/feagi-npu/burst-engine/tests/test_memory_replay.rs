// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0
//! Memory replay tests for NPU replay scheduling.

use feagi_npu_burst_engine::backend::CPUBackend;
use feagi_npu_burst_engine::npu::MemoryReplayFrame;
use feagi_npu_burst_engine::RustNPU;
use feagi_npu_neural::types::NeuronId;
use feagi_npu_runtime::StdRuntime;
use feagi_structures::genomic::cortical_area::{CoreCorticalType, CorticalID};

/// Create a minimal NPU instance for replay testing.
fn create_npu() -> RustNPU<StdRuntime, f32, CPUBackend> {
    let runtime = StdRuntime;
    let backend = CPUBackend::new();
    RustNPU::new(runtime, backend, 100, 1000, 10).expect("Failed to create NPU")
}

/// Add a single neuron at the given cortical area and coordinates.
fn add_neuron_at(
    npu: &mut RustNPU<StdRuntime, f32, CPUBackend>,
    cortical_idx: u32,
    x: u32,
    y: u32,
    z: u32,
) -> NeuronId {
    add_neuron_at_with_threshold(npu, cortical_idx, x, y, z, 1.0)
}

/// Add a neuron with an explicit fire threshold (for pattern-only replay tests).
fn add_neuron_at_with_threshold(
    npu: &mut RustNPU<StdRuntime, f32, CPUBackend>,
    cortical_idx: u32,
    x: u32,
    y: u32,
    z: u32,
    threshold: f32,
) -> NeuronId {
    npu.add_neuron(
        threshold,
        f32::MAX,
        0.1,
        0.0,
        0.0,
        0,
        5,
        1.0,
        u16::MAX,
        0,
        true,
        cortical_idx,
        x,
        y,
        z,
    )
    .expect("Failed to add neuron")
}

#[test]
fn test_memory_replay_fires_twin_next_burst() {
    let mut npu = create_npu();

    // Register core areas for deterministic neuron IDs.
    npu.register_cortical_area(0, CoreCorticalType::Death.to_cortical_id().as_base_64());
    npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());

    let memory_area_idx = 20u32;
    let upstream_area_idx = 30u32;
    let twin_area_idx = 31u32;

    let memory_id = CorticalID::try_from_bytes(b"mmem0001").unwrap();
    let upstream_id = CorticalID::try_from_bytes(b"csrc0001").unwrap();
    let twin_id = CorticalID::try_from_bytes(b"csrc0002").unwrap();

    npu.register_cortical_area(memory_area_idx, memory_id.as_base_64());
    npu.register_cortical_area(upstream_area_idx, upstream_id.as_base_64());
    npu.register_cortical_area(twin_area_idx, twin_id.as_base_64());

    npu.configure_fire_ledger_window(twin_area_idx, 1)
        .expect("Failed to configure fire ledger window");

    let twin_a = add_neuron_at(&mut npu, twin_area_idx, 0, 0, 0);
    let twin_b = add_neuron_at(&mut npu, twin_area_idx, 1, 0, 0);

    let memory_neuron_id = 50_000_000u32;
    npu.register_dynamic_neuron_mapping(memory_neuron_id, memory_id);
    npu.register_memory_twin_mapping(memory_area_idx, upstream_area_idx, twin_area_idx, 10.0);
    npu.register_memory_replay_frames(
        memory_neuron_id,
        vec![MemoryReplayFrame {
            offset: 0,
            upstream_area_idx,
            coords: vec![(0, 0, 0), (1, 0, 0)],
            membrane_potentials: None,
        }],
    );

    npu.inject_memory_neuron_to_fcl(memory_neuron_id, memory_area_idx, 5.0);
    let burst1 = npu.process_burst().expect("Burst failed").burst;
    let burst2 = npu.process_burst().expect("Burst failed").burst;
    assert_eq!(burst2, burst1 + 1);

    let window = npu
        .get_fire_ledger_dense_window_bitmaps(twin_area_idx, burst2, 1)
        .expect("Missing FireLedger window for twin area");
    assert!(
        window
            .iter()
            .any(|(_, bm)| bm.contains(twin_a.0) && bm.contains(twin_b.0)),
        "Expected replay to fire twin neurons on the next burst"
    );
}

#[test]
fn test_memory_replay_respects_offsets() {
    let mut npu = create_npu();

    npu.register_cortical_area(0, CoreCorticalType::Death.to_cortical_id().as_base_64());
    npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());

    let memory_area_idx = 22u32;
    let upstream_area_idx = 32u32;
    let twin_area_idx = 33u32;

    let memory_id = CorticalID::try_from_bytes(b"mmem0002").unwrap();
    let upstream_id = CorticalID::try_from_bytes(b"csrc0003").unwrap();
    let twin_id = CorticalID::try_from_bytes(b"csrc0004").unwrap();

    npu.register_cortical_area(memory_area_idx, memory_id.as_base_64());
    npu.register_cortical_area(upstream_area_idx, upstream_id.as_base_64());
    npu.register_cortical_area(twin_area_idx, twin_id.as_base_64());

    npu.configure_fire_ledger_window(twin_area_idx, 1)
        .expect("Failed to configure fire ledger window");

    let twin_neuron = add_neuron_at(&mut npu, twin_area_idx, 0, 0, 0);

    let memory_neuron_id = 50_000_010u32;
    npu.register_dynamic_neuron_mapping(memory_neuron_id, memory_id);
    npu.register_memory_twin_mapping(memory_area_idx, upstream_area_idx, twin_area_idx, 10.0);
    npu.register_memory_replay_frames(
        memory_neuron_id,
        vec![MemoryReplayFrame {
            offset: 2,
            upstream_area_idx,
            coords: vec![(0, 0, 0)],
            membrane_potentials: None,
        }],
    );

    npu.inject_memory_neuron_to_fcl(memory_neuron_id, memory_area_idx, 5.0);
    let _burst1 = npu.process_burst().expect("Burst failed").burst;

    let burst2 = npu.process_burst().expect("Burst failed").burst;
    let window2 = npu
        .get_fire_ledger_dense_window_bitmaps(twin_area_idx, burst2, 1)
        .expect("Missing FireLedger window for burst2");
    assert!(
        window2.iter().all(|(_, bm)| !bm.contains(twin_neuron.0)),
        "Expected no replay firing at burst2"
    );

    let burst3 = npu.process_burst().expect("Burst failed").burst;
    let window3 = npu
        .get_fire_ledger_dense_window_bitmaps(twin_area_idx, burst3, 1)
        .expect("Missing FireLedger window for burst3");
    assert!(
        window3.iter().all(|(_, bm)| !bm.contains(twin_neuron.0)),
        "Expected no replay firing at burst3"
    );

    let burst4 = npu.process_burst().expect("Burst failed").burst;
    let window4 = npu
        .get_fire_ledger_dense_window_bitmaps(twin_area_idx, burst4, 1)
        .expect("Missing FireLedger window for burst4");
    assert!(
        window4.iter().any(|(_, bm)| bm.contains(twin_neuron.0)),
        "Expected replay firing at burst4 (offset=2)"
    );
}

/// Pattern-only replay (no stored MPs) must force-fire twin voxels even when
/// their LIF threshold is far above the old fixed 1.0 inject potential.
#[test]
fn test_memory_replay_force_fires_high_threshold_twin_without_mp() {
    let mut npu = create_npu();

    npu.register_cortical_area(0, CoreCorticalType::Death.to_cortical_id().as_base_64());
    npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());

    let memory_area_idx = 24u32;
    let upstream_area_idx = 34u32;
    let twin_area_idx = 35u32;

    let memory_id = CorticalID::try_from_bytes(b"mmem0003").unwrap();
    let upstream_id = CorticalID::try_from_bytes(b"csrc0005").unwrap();
    let twin_id = CorticalID::try_from_bytes(b"csrc0006").unwrap();

    npu.register_cortical_area(memory_area_idx, memory_id.as_base_64());
    npu.register_cortical_area(upstream_area_idx, upstream_id.as_base_64());
    npu.register_cortical_area(twin_area_idx, twin_id.as_base_64());

    npu.configure_fire_ledger_window(twin_area_idx, 1)
        .expect("Failed to configure fire ledger window");

    let twin_low = add_neuron_at_with_threshold(&mut npu, twin_area_idx, 0, 0, 0, 1.0);
    let twin_mid = add_neuron_at_with_threshold(&mut npu, twin_area_idx, 0, 1, 0, 11.0);
    let twin_high = add_neuron_at_with_threshold(&mut npu, twin_area_idx, 0, 3, 0, 31.0);

    let memory_neuron_id = 50_000_020u32;
    npu.register_dynamic_neuron_mapping(memory_neuron_id, memory_id);
    npu.register_memory_twin_mapping(memory_area_idx, upstream_area_idx, twin_area_idx, 1.0);
    npu.register_memory_replay_frames(
        memory_neuron_id,
        vec![MemoryReplayFrame {
            offset: 0,
            upstream_area_idx,
            coords: vec![(0, 0, 0), (0, 1, 0), (0, 3, 0)],
            membrane_potentials: None,
        }],
    );

    npu.inject_memory_neuron_to_fcl(memory_neuron_id, memory_area_idx, 5.0);
    let burst1 = npu.process_burst().expect("Burst failed").burst;
    let burst2 = npu.process_burst().expect("Burst failed").burst;
    assert_eq!(burst2, burst1 + 1);

    let window = npu
        .get_fire_ledger_dense_window_bitmaps(twin_area_idx, burst2, 1)
        .expect("Missing FireLedger window for twin area");
    assert!(
        window.iter().any(|(_, bm)| {
            bm.contains(twin_low.0) && bm.contains(twin_mid.0) && bm.contains(twin_high.0)
        }),
        "Expected pattern-only replay to force-fire all stored twin coords"
    );
}

/// `mp_driven_psp` on the memory area writes the memory neuron's firing
/// potential onto each replayed twin coordinate.
#[test]
fn test_mp_driven_memory_replay_stamps_firing_potential_on_twin() {
    let mut npu = create_npu();

    npu.register_cortical_area(0, CoreCorticalType::Death.to_cortical_id().as_base_64());
    npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());

    let memory_area_idx = 26u32;
    let upstream_area_idx = 36u32;
    let twin_area_idx = 37u32;

    let memory_id = CorticalID::try_from_bytes(b"mmem0004").unwrap();
    let upstream_id = CorticalID::try_from_bytes(b"csrc0007").unwrap();
    let twin_id = CorticalID::try_from_bytes(b"csrc0008").unwrap();

    npu.register_cortical_area(memory_area_idx, memory_id.as_base_64());
    npu.register_cortical_area(upstream_area_idx, upstream_id.as_base_64());
    npu.register_cortical_area(twin_area_idx, twin_id.as_base_64());
    npu.set_mp_driven_psp_flag(memory_id, true);

    npu.configure_fire_ledger_window(twin_area_idx, 1)
        .expect("Failed to configure fire ledger window");

    let _twin_a = add_neuron_at(&mut npu, twin_area_idx, 0, 0, 0);
    let _twin_b = add_neuron_at(&mut npu, twin_area_idx, 1, 0, 0);

    let memory_neuron_id = 50_000_030u32;
    let firing_potential = 42.5f32;
    npu.register_dynamic_neuron_mapping(memory_neuron_id, memory_id);
    npu.register_memory_twin_mapping(memory_area_idx, upstream_area_idx, twin_area_idx, 1.0);
    npu.register_memory_replay_frames(
        memory_neuron_id,
        vec![MemoryReplayFrame {
            offset: 0,
            upstream_area_idx,
            coords: vec![(0, 0, 0), (1, 0, 0)],
            membrane_potentials: None,
        }],
    );

    npu.inject_memory_neuron_to_fcl(memory_neuron_id, memory_area_idx, firing_potential);
    npu.process_burst().expect("Burst failed");
    npu.process_burst().expect("Burst failed");

    let queue = npu.get_current_fire_queue();
    let twin_fires = queue
        .get(&twin_area_idx)
        .expect("twin area missing from fire queue");
    let potentials = &twin_fires.4;
    assert_eq!(potentials.len(), 2, "both replay coordinates should fire");
    assert!(
        potentials
            .iter()
            .all(|potential| (*potential - firing_potential).abs() < f32::EPSILON),
        "twin potentials {potentials:?} should equal the memory neuron firing potential {firing_potential}"
    );
}

/// Fire one memory neuron with `fire_kind` and report whether its replay fired the twin on the
/// next burst. `recall_only` sets the memory area's `replay_trigger` flag.
fn replay_fires_twin(recall_only: bool, fire_kind: u8) -> bool {
    use feagi_npu_burst_engine::MemoryAssociativeLifParams;

    let mut npu = create_npu();
    npu.register_cortical_area(0, CoreCorticalType::Death.to_cortical_id().as_base_64());
    npu.register_cortical_area(1, CoreCorticalType::Power.to_cortical_id().as_base_64());

    let memory_area_idx = 40u32;
    let upstream_area_idx = 50u32;
    let twin_area_idx = 51u32;

    let memory_id = CorticalID::try_from_bytes(b"mmem0010").unwrap();
    let upstream_id = CorticalID::try_from_bytes(b"csrc0010").unwrap();
    let twin_id = CorticalID::try_from_bytes(b"csrc0011").unwrap();

    npu.register_cortical_area(memory_area_idx, memory_id.as_base_64());
    npu.register_cortical_area(upstream_area_idx, upstream_id.as_base_64());
    npu.register_cortical_area(twin_area_idx, twin_id.as_base_64());
    npu.configure_fire_ledger_window(twin_area_idx, 1)
        .expect("Failed to configure fire ledger window");
    npu.set_memory_associative_lif_params(
        memory_area_idx,
        MemoryAssociativeLifParams {
            replay_recall_only: recall_only,
            ..Default::default()
        },
    );

    let twin = add_neuron_at(&mut npu, twin_area_idx, 0, 0, 0);
    let memory_neuron_id = 50_000_100u32;
    npu.register_dynamic_neuron_mapping(memory_neuron_id, memory_id);
    npu.register_memory_twin_mapping(memory_area_idx, upstream_area_idx, twin_area_idx, 10.0);
    npu.register_memory_replay_frames(
        memory_neuron_id,
        vec![MemoryReplayFrame {
            offset: 0,
            upstream_area_idx,
            coords: vec![(0, 0, 0)],
            membrane_potentials: None,
        }],
    );

    npu.inject_memory_neuron_to_fcl_with_kind(memory_neuron_id, memory_area_idx, 5.0, fire_kind);
    let burst1 = npu.process_burst().expect("Burst failed").burst;
    let burst2 = npu.process_burst().expect("Burst failed").burst;
    assert_eq!(burst2, burst1 + 1);
    npu.get_fire_ledger_dense_window_bitmaps(twin_area_idx, burst2, 1)
        .expect("Missing FireLedger window for twin area")
        .iter()
        .any(|(_, bm)| bm.contains(twin.0))
}

#[test]
fn test_replay_trigger_recall_only_skips_episodic_fire() {
    use feagi_npu_burst_engine::FIRE_KIND_EPISODIC_MEMORY;
    assert!(!replay_fires_twin(true, FIRE_KIND_EPISODIC_MEMORY));
}

#[test]
fn test_replay_trigger_recall_only_replays_associative_fire() {
    use feagi_npu_burst_engine::FIRE_KIND_STDP_ELIGIBLE;
    assert!(replay_fires_twin(true, FIRE_KIND_STDP_ELIGIBLE));
}

#[test]
fn test_replay_trigger_any_fire_replays_both_kinds() {
    use feagi_npu_burst_engine::{FIRE_KIND_EPISODIC_MEMORY, FIRE_KIND_STDP_ELIGIBLE};
    assert!(replay_fires_twin(false, FIRE_KIND_EPISODIC_MEMORY));
    assert!(replay_fires_twin(false, FIRE_KIND_STDP_ELIGIBLE));
}
