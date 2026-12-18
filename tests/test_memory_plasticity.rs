// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

/*!
Memory + plasticity integration tests.

These tests validate:
- Memory area registration configures FireLedger tracking
- Upstream firing is archived and available for pattern detection
- Memory neuron allocation behavior is correct and deterministic
*/

use feagi_brain_development::{ConnectomeManager, Neuroembryogenesis};
use feagi_evolutionary::load_genome_from_file;
use feagi_npu_burst_engine::backend::CPUBackend;
use feagi_npu_burst_engine::npu::MemoryReplayFrame;
use feagi_npu_burst_engine::{DynamicNPU, TracingMutex};
use feagi_npu_neural::types::NeuronId;
use feagi_npu_plasticity::{
    AsyncPlasticityExecutor, MemoryMpMode, MemoryNeuronArray, MemoryNeuronLifecycleConfig,
    MpChangeEncoding, PatternConfig, PatternDetector, PlasticityCommand, PlasticityConfig,
    PlasticityExecutor, PlasticityService, ReplayFrame,
};
use feagi_npu_runtime::StdRuntime;
use feagi_structures::genomic::cortical_area::CorticalID;
use parking_lot::RwLock;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

fn build_npu(tag: &'static str) -> Arc<TracingMutex<DynamicNPU>> {
    Arc::new(TracingMutex::new(
        DynamicNPU::new_f32(StdRuntime::new(), CPUBackend::new(), 16, 16, 8)
            .expect("Failed to create NPU"),
        tag,
    ))
}

fn create_single_neuron_area(npu: &Arc<TracingMutex<DynamicNPU>>, cortical_idx: u32, name: &str) {
    let mut npu_lock = npu.lock().unwrap();
    npu_lock.register_cortical_area(cortical_idx, name.to_string());
    npu_lock
        .create_cortical_area_neurons(
            cortical_idx,
            1,
            1,
            1,
            1,
            0.1,
            0.0,
            0.0,
            0.0,
            f32::MAX,
            0.0,
            0.0,
            0.0,
            0,
            0,
            1.0,
            0,
            0,
            false,
        )
        .expect("Failed to create neurons");
}

/// Create a cortical area with multiple neurons and return their IDs.
fn create_multi_neuron_area(
    npu: &Arc<TracingMutex<DynamicNPU>>,
    cortical_idx: u32,
    name: &str,
    neuron_count: u32,
) -> Vec<u32> {
    let mut npu_lock = npu.lock().unwrap();
    npu_lock.register_cortical_area(cortical_idx, name.to_string());
    npu_lock
        .create_cortical_area_neurons(
            cortical_idx,
            neuron_count,
            1,
            1,
            1,
            0.1,
            0.0,
            0.0,
            0.0,
            f32::MAX,
            0.0,
            0.0,
            0.0,
            0,
            0,
            1.0,
            0,
            0,
            false,
        )
        .expect("Failed to create neurons");
    npu_lock.get_neurons_in_cortical_area(cortical_idx)
}

fn inject_and_burst(npu: &Arc<TracingMutex<DynamicNPU>>, neuron_id: u32, potential: f32) -> u64 {
    let mut npu_lock = npu.lock().unwrap();
    npu_lock.inject_sensory_with_potentials(&[(NeuronId(neuron_id), potential)]);
    npu_lock.process_burst().expect("Burst failed").burst
}

fn drain_plasticity_commands(service: &PlasticityService) -> Vec<PlasticityCommand> {
    let mut commands = Vec::new();
    for _ in 0..500 {
        let drained = service.drain_commands();
        if !drained.is_empty() {
            commands.extend(drained);
            break;
        }
    }
    commands
}

fn wait_for_commands(service: &PlasticityService) -> Vec<PlasticityCommand> {
    let mut commands = Vec::new();
    for _ in 0..10_000 {
        let drained = service.drain_commands();
        if !drained.is_empty() {
            commands.extend(drained);
            break;
        }
        std::thread::yield_now();
    }
    commands
}

/// Drain plasticity commands from an [`AsyncPlasticityExecutor`] (same contract as [`wait_for_commands`]).
fn wait_for_executor_commands(
    exec: &Arc<Mutex<AsyncPlasticityExecutor>>,
) -> Vec<PlasticityCommand> {
    let mut commands = Vec::new();
    for _ in 0..10_000 {
        let drained = exec.lock().unwrap().drain_commands();
        if !drained.is_empty() {
            commands.extend(drained);
            break;
        }
        std::thread::yield_now();
    }
    commands
}

fn cortical_id_by_name(genome: &feagi_evolutionary::RuntimeGenome, name: &str) -> CorticalID {
    genome
        .cortical_areas
        .iter()
        .find(|(_, area)| area.name == name)
        .map(|(id, _)| *id)
        .unwrap_or_else(|| panic!("Missing cortical area named '{}'", name))
}

#[test]
fn test_associative_mem_genome_l1_l2_do_not_drive_m1_m2_firing() {
    let genome_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/genomes/associative_mem_genome.json");
    let genome =
        load_genome_from_file(&genome_path).expect("Failed to load associative_mem_genome.json");

    let runtime = StdRuntime::new();
    let backend = CPUBackend::new();
    let npu = Arc::new(TracingMutex::new(
        DynamicNPU::new_f32(runtime, backend, 100_000, 100_000, 10).expect("Failed to create NPU"),
        "associative_mem_genome_test",
    ));

    let manager = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
        Arc::clone(&npu),
    )));
    {
        let mut manager_write = manager.write();
        manager_write.setup_core_morphologies_for_testing();
    }

    let mut neuroembryogenesis = Neuroembryogenesis::new(manager.clone());
    neuroembryogenesis
        .develop_from_genome(&genome)
        .expect("Failed to develop from associative_mem_genome.json");

    let l1_id = cortical_id_by_name(&genome, "l1");
    let l2_id = cortical_id_by_name(&genome, "l2");
    let m1_id = cortical_id_by_name(&genome, "m1");
    let m2_id = cortical_id_by_name(&genome, "m2");

    let manager_read = manager.read();
    let l1_idx = manager_read
        .get_cortical_idx(&l1_id)
        .expect("Missing l1 cortical idx");
    let l2_idx = manager_read
        .get_cortical_idx(&l2_id)
        .expect("Missing l2 cortical idx");
    let m1_idx = manager_read
        .get_cortical_idx(&m1_id)
        .expect("Missing m1 cortical idx");
    let m2_idx = manager_read
        .get_cortical_idx(&m2_id)
        .expect("Missing m2 cortical idx");
    drop(manager_read);

    let mut npu_lock = npu.lock().unwrap();
    let l1_neurons = npu_lock.get_neurons_in_cortical_area(l1_idx);
    let l2_neurons = npu_lock.get_neurons_in_cortical_area(l2_idx);
    let m1_neurons = npu_lock.get_neurons_in_cortical_area(m1_idx);
    let m2_neurons = npu_lock.get_neurons_in_cortical_area(m2_idx);

    assert_eq!(l1_neurons.len(), 1, "Expected 1 neuron in l1");
    assert_eq!(l2_neurons.len(), 1, "Expected 1 neuron in l2");
    assert_eq!(m1_neurons.len(), 1, "Expected 1 neuron in m1");
    assert_eq!(m2_neurons.len(), 1, "Expected 1 neuron in m2");

    // Episodic memory mappings do not create physical synapses from l1/l2 to m1/m2.
    assert!(
        npu_lock.get_outgoing_synapses(l1_neurons[0]).is_empty(),
        "l1 should not have physical synapses to m1 (episodic_memory is semantic-only)"
    );
    assert!(
        npu_lock.get_outgoing_synapses(l2_neurons[0]).is_empty(),
        "l2 should not have physical synapses to m2 (episodic_memory is semantic-only)"
    );

    npu_lock
        .configure_fire_ledger_window(m1_idx, 3)
        .expect("Failed to configure FireLedger for m1");
    npu_lock
        .configure_fire_ledger_window(m2_idx, 3)
        .expect("Failed to configure FireLedger for m2");

    let mut last_burst = 0;
    for _ in 0..3 {
        npu_lock.inject_sensory_with_potentials(&[
            (NeuronId(l1_neurons[0]), 10.0),
            (NeuronId(l2_neurons[0]), 10.0),
        ]);
        last_burst = npu_lock.process_burst().expect("Burst failed").burst;
    }

    let m1_window = npu_lock
        .get_fire_ledger_dense_window_bitmaps(m1_idx, last_burst, 3)
        .expect("Missing FireLedger window for m1");
    let m2_window = npu_lock
        .get_fire_ledger_dense_window_bitmaps(m2_idx, last_burst, 3)
        .expect("Missing FireLedger window for m2");

    assert!(
        m1_window.iter().all(|(_, bm)| bm.is_empty()),
        "m1 neurons should not fire when only l1 is driven (episodic_memory is semantic-only)"
    );
    assert!(
        m2_window.iter().all(|(_, bm)| bm.is_empty()),
        "m2 neurons should not fire when only l2 is driven (episodic_memory is semantic-only)"
    );
}

/// End-to-end associative memory flow for the reference genome.
#[test]
fn test_associative_mem_genome_creates_memory_synapse_between_m1_m2() {
    let genome_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/genomes/associative_mem_genome.json");
    let genome =
        load_genome_from_file(&genome_path).expect("Failed to load associative_mem_genome.json");

    let runtime = StdRuntime::new();
    let backend = CPUBackend::new();
    let npu = Arc::new(TracingMutex::new(
        DynamicNPU::new_f32(runtime, backend, 100_000, 100_000, 10).expect("Failed to create NPU"),
        "associative_mem_genome_synapse_test",
    ));

    let manager = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
        Arc::clone(&npu),
    )));
    {
        let mut manager_write = manager.write();
        manager_write.setup_core_morphologies_for_testing();
    }

    let mut neuroembryogenesis = Neuroembryogenesis::new(manager.clone());
    neuroembryogenesis
        .develop_from_genome(&genome)
        .expect("Failed to develop from associative_mem_genome.json");

    let l1_id = cortical_id_by_name(&genome, "l1");
    let l2_id = cortical_id_by_name(&genome, "l2");
    let m1_id = cortical_id_by_name(&genome, "m1");
    let m2_id = cortical_id_by_name(&genome, "m2");

    let manager_read = manager.read();
    let l1_idx = manager_read
        .get_cortical_idx(&l1_id)
        .expect("Missing l1 cortical idx");
    let l2_idx = manager_read
        .get_cortical_idx(&l2_id)
        .expect("Missing l2 cortical idx");
    let m1_idx = manager_read
        .get_cortical_idx(&m1_id)
        .expect("Missing m1 cortical idx");
    let m2_idx = manager_read
        .get_cortical_idx(&m2_id)
        .expect("Missing m2 cortical idx");

    let m1_area = manager_read
        .get_cortical_area(&m1_id)
        .expect("Missing m1 cortical area");
    let m2_area = manager_read
        .get_cortical_area(&m2_id)
        .expect("Missing m2 cortical area");

    let m1_temporal_depth = m1_area
        .properties
        .get("temporal_depth")
        .or_else(|| m1_area.properties.get("tmpdpt"))
        .and_then(|v| v.as_u64())
        .unwrap_or_else(|| panic!("Missing m1 temporal depth"));
    let m2_temporal_depth = m2_area
        .properties
        .get("temporal_depth")
        .or_else(|| m2_area.properties.get("tmpdpt"))
        .and_then(|v| v.as_u64())
        .unwrap_or_else(|| panic!("Missing m2 temporal depth"));

    let m1_upstream = manager_read.get_upstream_cortical_areas(&m1_id);
    let m2_upstream = manager_read.get_upstream_cortical_areas(&m2_id);
    assert!(
        m1_upstream.contains(&l1_idx),
        "Expected l1 to be an upstream area for m1"
    );
    assert!(
        m2_upstream.contains(&l2_idx),
        "Expected l2 to be an upstream area for m2"
    );
    drop(manager_read);

    let service = PlasticityService::new(
        PlasticityConfig::default(),
        feagi_npu_plasticity::create_memory_stats_cache(),
        npu.clone(),
    );
    service.start();
    service.register_memory_area(
        m1_idx,
        "m1".to_string(),
        m1_temporal_depth as u32,
        m1_upstream,
        None,
        MemoryMpMode::PatternOnly,
    );
    service.register_memory_area(
        m2_idx,
        "m2".to_string(),
        m2_temporal_depth as u32,
        m2_upstream,
        None,
        MemoryMpMode::PatternOnly,
    );

    let (l1_neuron, l2_neuron) = {
        let npu_lock = npu.lock().unwrap();
        let l1_neurons = npu_lock.get_neurons_in_cortical_area(l1_idx);
        let l2_neurons = npu_lock.get_neurons_in_cortical_area(l2_idx);
        (l1_neurons[0], l2_neurons[0])
    };

    let mut memory_neuron_ids = HashMap::new();
    let mut replay_frames_by_area: HashMap<u32, Vec<ReplayFrame>> = HashMap::new();
    let mut synapse_created = false;

    for _ in 0..5 {
        let burst = {
            let mut npu_lock = npu.lock().unwrap();
            npu_lock.inject_sensory_with_potentials(&[
                (NeuronId(l1_neuron), 10.0),
                (NeuronId(l2_neuron), 10.0),
            ]);
            npu_lock.process_burst().expect("Burst failed").burst
        };
        service.notify_burst(burst);
        let commands = wait_for_commands(&service);
        for command in &commands {
            if let PlasticityCommand::InjectMemoryNeuronToFCL {
                area_idx,
                replay_frames,
                ..
            } = command
            {
                if !replay_frames.is_empty() {
                    replay_frames_by_area.insert(*area_idx, replay_frames.clone());
                }
            }
        }
        apply_plasticity_commands_with_manager(&npu, &manager, &commands, &mut memory_neuron_ids);

        let memory_burst = {
            let npu_lock = npu.lock().unwrap();
            npu_lock.process_burst().expect("Burst failed").burst
        };

        if let (Some(&m1_mem), Some(&m2_mem)) = (
            memory_neuron_ids.get(&m1_idx),
            memory_neuron_ids.get(&m2_idx),
        ) {
            let m1_window = npu
                .lock()
                .unwrap()
                .get_fire_ledger_dense_window_bitmaps(m1_idx, memory_burst, 1)
                .expect("Missing FireLedger window for m1");
            let m2_window = npu
                .lock()
                .unwrap()
                .get_fire_ledger_dense_window_bitmaps(m2_idx, memory_burst, 1)
                .expect("Missing FireLedger window for m2");
            assert!(
                m1_window.iter().any(|(_, bm)| bm.contains(m1_mem)),
                "Expected m1 memory neuron to fire"
            );
            assert!(
                m2_window.iter().any(|(_, bm)| bm.contains(m2_mem)),
                "Expected m2 memory neuron to fire"
            );

            let outgoing = npu.lock().unwrap().get_outgoing_synapses(m1_mem);
            synapse_created = outgoing.iter().any(|(target, _, _, _)| *target == m2_mem);
            if synapse_created {
                break;
            }
        }
    }

    assert!(
        memory_neuron_ids.contains_key(&m1_idx),
        "Expected memory neuron creation for m1"
    );
    assert!(
        memory_neuron_ids.contains_key(&m2_idx),
        "Expected memory neuron creation for m2"
    );
    assert!(
        synapse_created,
        "Expected associative synapse between m1 and m2 memory neurons"
    );

    let l2_twin_id = manager
        .read()
        .get_memory_twin_for_upstream_idx(m2_idx, l2_idx)
        .expect("Missing l2 twin for m2");
    let l2_twin_idx = manager
        .read()
        .get_cortical_idx(&l2_twin_id)
        .expect("Missing l2 twin cortical idx");

    let l1_only_burst = {
        let mut npu_lock = npu.lock().unwrap();
        npu_lock.inject_sensory_with_potentials(&[(NeuronId(l1_neuron), 10.0)]);
        npu_lock.process_burst().expect("Burst failed").burst
    };
    service.notify_burst(l1_only_burst);
    let l1_only_commands = wait_for_commands(&service);
    for command in &l1_only_commands {
        if let PlasticityCommand::InjectMemoryNeuronToFCL {
            area_idx,
            replay_frames,
            ..
        } = command
        {
            if !replay_frames.is_empty() {
                replay_frames_by_area.insert(*area_idx, replay_frames.clone());
            }
        }
    }
    apply_plasticity_commands_with_manager(
        &npu,
        &manager,
        &l1_only_commands,
        &mut memory_neuron_ids,
    );

    let m1_mem = *memory_neuron_ids
        .get(&m1_idx)
        .expect("Missing m1 memory neuron id");
    let m2_mem = *memory_neuron_ids
        .get(&m2_idx)
        .expect("Missing m2 memory neuron id");

    let m1_fire_burst = {
        let npu_lock = npu.lock().unwrap();
        npu_lock.process_burst().expect("Burst failed").burst
    };
    let m1_window = npu
        .lock()
        .unwrap()
        .get_fire_ledger_dense_window_bitmaps(m1_idx, m1_fire_burst, 1)
        .expect("Missing FireLedger window for m1 after l1-only");
    assert!(
        m1_window.iter().any(|(_, bm)| bm.contains(m1_mem)),
        "Expected l1-only to activate m1 memory neuron"
    );

    let m2_fire_burst = {
        let npu_lock = npu.lock().unwrap();
        npu_lock.process_burst().expect("Burst failed").burst
    };
    let m2_window = npu
        .lock()
        .unwrap()
        .get_fire_ledger_dense_window_bitmaps(m2_idx, m2_fire_burst, 1)
        .expect("Missing FireLedger window for m2 after m1 activation");
    assert!(
        m2_window.iter().any(|(_, bm)| bm.contains(m2_mem)),
        "Expected associative synapse to activate m2 memory neuron"
    );

    let replay_frames = replay_frames_by_area
        .get(&m2_idx)
        .expect("Missing replay frames for m2");
    assert!(
        !replay_frames.is_empty(),
        "Expected replay frames for m2 to be non-empty"
    );
    let max_offset = replay_frames
        .iter()
        .map(|frame| frame.offset)
        .max()
        .expect("Missing replay frame offsets for m2");
    let mut l2_twin_fired = false;
    for _ in 0..=max_offset {
        let npu_lock = npu.lock().unwrap();
        let result = npu_lock.process_burst().expect("Burst failed");
        if result
            .fired_neurons
            .iter()
            .any(|id| npu_lock.get_neuron_cortical_area(id.0) == Some(l2_twin_idx))
        {
            l2_twin_fired = true;
        }
    }

    assert!(
        l2_twin_fired,
        "Expected m2 memory activation to replay into l2 twin"
    );
}

fn wait_for_memory_neurons(service: &PlasticityService, expected_count: usize) -> bool {
    for _ in 0..10_000 {
        let stats = service.get_stats();
        if stats.memory_neurons_created >= expected_count {
            return true;
        }
        std::thread::yield_now();
    }
    false
}

fn apply_plasticity_commands(npu: &Arc<TracingMutex<DynamicNPU>>, commands: &[PlasticityCommand]) {
    if commands.is_empty() {
        return;
    }
    let mut npu_lock = npu.lock().unwrap();
    for command in commands {
        match command {
            PlasticityCommand::RegisterMemoryNeuron { .. } => {}
            PlasticityCommand::MemoryNeuronConvertedToLtm { .. } => {}
            PlasticityCommand::InjectMemoryNeuronToFCL {
                neuron_id,
                area_idx,
                membrane_potential,
                replay_frames,
                ..
            } => {
                npu_lock.inject_memory_neuron_to_fcl(*neuron_id, *area_idx, *membrane_potential);
                if !replay_frames.is_empty() {
                    let frames: Vec<MemoryReplayFrame> = replay_frames
                        .iter()
                        .map(|frame| MemoryReplayFrame {
                            offset: frame.offset,
                            upstream_area_idx: frame.upstream_area_idx,
                            coords: frame.coords.clone(),
                            membrane_potentials: frame.membrane_potentials.clone(),
                        })
                        .collect();
                    npu_lock.register_memory_replay_frames(*neuron_id, frames);
                }
            }
            PlasticityCommand::UpdateWeightsDelta { .. } => {}
            PlasticityCommand::UpdateStateCounters { .. } => {}
            PlasticityCommand::ResetMemoryNeuronsInArea { .. } => {}
            PlasticityCommand::MemoryNeuronRemoved { .. } => {}
        }
    }
}

/// Apply plasticity commands and register memory neuron mappings in the NPU.
fn apply_plasticity_commands_with_manager(
    npu: &Arc<TracingMutex<DynamicNPU>>,
    manager: &Arc<RwLock<ConnectomeManager>>,
    commands: &[PlasticityCommand],
    memory_neuron_ids: &mut HashMap<u32, u32>,
) {
    if commands.is_empty() {
        return;
    }
    let mut npu_lock = npu.lock().unwrap();
    for command in commands {
        match command {
            PlasticityCommand::RegisterMemoryNeuron {
                neuron_id,
                area_idx,
                ..
            } => {
                let cortical_id = *manager
                    .read()
                    .get_cortical_id(*area_idx)
                    .unwrap_or_else(|| panic!("Missing cortical ID for area {}", area_idx));
                npu_lock.register_dynamic_neuron_mapping(*neuron_id, cortical_id);
                memory_neuron_ids.insert(*area_idx, *neuron_id);
            }
            PlasticityCommand::MemoryNeuronConvertedToLtm { .. } => {}
            PlasticityCommand::InjectMemoryNeuronToFCL {
                neuron_id,
                area_idx,
                membrane_potential,
                replay_frames,
                ..
            } => {
                npu_lock.inject_memory_neuron_to_fcl(*neuron_id, *area_idx, *membrane_potential);
                if !replay_frames.is_empty() {
                    let frames: Vec<MemoryReplayFrame> = replay_frames
                        .iter()
                        .map(|frame| MemoryReplayFrame {
                            offset: frame.offset,
                            upstream_area_idx: frame.upstream_area_idx,
                            coords: frame.coords.clone(),
                            membrane_potentials: frame.membrane_potentials.clone(),
                        })
                        .collect();
                    npu_lock.register_memory_replay_frames(*neuron_id, frames);
                }
            }
            PlasticityCommand::UpdateWeightsDelta { .. } => {}
            PlasticityCommand::UpdateStateCounters { .. } => {}
            PlasticityCommand::ResetMemoryNeuronsInArea { .. } => {}
            PlasticityCommand::MemoryNeuronRemoved { .. } => {}
        }
    }
}

#[test]
fn test_memory_area_registration_tracks_fire_ledger() {
    let npu = build_npu("memory-fire-ledger-test-npu");
    let service = PlasticityService::new(
        PlasticityConfig::default(),
        feagi_npu_plasticity::create_memory_stats_cache(),
        npu.clone(),
    );

    let upstream_idx = 7u32;
    let temporal_depth = 3u32;
    service.register_memory_area(
        100,
        "mem_00".to_string(),
        temporal_depth,
        vec![upstream_idx],
        None,
        MemoryMpMode::PatternOnly,
    );

    let configs = npu.lock().unwrap().get_all_fire_ledger_configs();
    let window = configs
        .iter()
        .find(|(idx, _)| *idx == upstream_idx)
        .map(|(_, w)| *w)
        .expect("FireLedger window should be configured for upstream area");
    assert_eq!(window, temporal_depth as usize);
}

#[test]
fn test_upstream_firing_is_available_for_pattern_detection() {
    let npu = build_npu("memory-pattern-test-npu");
    create_single_neuron_area(&npu, 7, "upstream");

    let service = PlasticityService::new(
        PlasticityConfig::default(),
        feagi_npu_plasticity::create_memory_stats_cache(),
        npu.clone(),
    );
    service.register_memory_area(
        100,
        "mem_00".to_string(),
        1,
        vec![7],
        None,
        MemoryMpMode::PatternOnly,
    );

    let upstream_neuron_id = {
        let npu_lock = npu.lock().unwrap();
        let ids = npu_lock.get_neurons_in_cortical_area(7);
        assert_eq!(ids.len(), 1);
        ids[0]
    };

    let burst = inject_and_burst(&npu, upstream_neuron_id, 10.0);

    let window = npu
        .lock()
        .unwrap()
        .get_fire_ledger_dense_window_bitmaps(7, burst, 1)
        .expect("FireLedger window unavailable");
    assert_eq!(window.len(), 1);

    let fired_ids: HashSet<u32> = window[0].1.iter().collect();
    assert!(fired_ids.contains(&upstream_neuron_id));

    let detector = PatternDetector::new(PatternConfig::default());
    let pattern = detector.detect_pattern(100, &[7], burst, vec![fired_ids], Some(1));
    assert!(pattern.is_some());
}

#[test]
fn test_memory_neuron_allocation_is_deterministic() {
    let mut memory_array = MemoryNeuronArray::new(100);
    let lifecycle_config = MemoryNeuronLifecycleConfig::default();

    let neuron_a = memory_array
        .create_memory_neuron(0xAAAA, 10, 1, &lifecycle_config)
        .expect("Failed to create first memory neuron");
    let neuron_b = memory_array
        .create_memory_neuron(0xBBBB, 10, 2, &lifecycle_config)
        .expect("Failed to create second memory neuron");

    let id_a = memory_array
        .get_neuron_id(neuron_a)
        .expect("Missing memory neuron ID");
    let id_b = memory_array
        .get_neuron_id(neuron_b)
        .expect("Missing memory neuron ID");

    assert_ne!(id_a, id_b);
    assert!(feagi_npu_plasticity::NeuronIdManager::is_memory_neuron_id(
        id_a
    ));
    assert!(feagi_npu_plasticity::NeuronIdManager::is_memory_neuron_id(
        id_b
    ));
}

#[test]
fn test_memory_command_flow_creates_and_reactivates() {
    let npu = build_npu("memory-command-flow-npu");
    create_single_neuron_area(&npu, 7, "upstream");

    let service = PlasticityService::new(
        PlasticityConfig::default(),
        feagi_npu_plasticity::create_memory_stats_cache(),
        npu.clone(),
    );
    service.start();
    service.register_memory_area(
        100,
        "mem_00".to_string(),
        1,
        vec![7],
        None,
        MemoryMpMode::PatternOnly,
    );

    let upstream_neuron_id = {
        let npu_lock = npu.lock().unwrap();
        let ids = npu_lock.get_neurons_in_cortical_area(7);
        ids[0]
    };

    let burst = inject_and_burst(&npu, upstream_neuron_id, 10.0);
    service.notify_burst(burst);

    let commands = wait_for_commands(&service);
    assert!(
        commands
            .iter()
            .any(|c| matches!(c, PlasticityCommand::InjectMemoryNeuronToFCL { .. })),
        "Expected InjectMemoryNeuronToFCL command"
    );

    apply_plasticity_commands(&npu, &commands);
    let result = {
        let npu_lock = npu.lock().unwrap();
        npu_lock.process_burst().expect("Burst failed")
    };
    let memory_fired = result
        .fired_neurons
        .iter()
        .any(|id| feagi_npu_plasticity::NeuronIdManager::is_memory_neuron_id(id.0));
    assert!(
        memory_fired,
        "Expected memory neuron to fire after injection"
    );

    let burst_again = inject_and_burst(&npu, upstream_neuron_id, 10.0);
    service.notify_burst(burst_again);
    let commands_again = wait_for_commands(&service);
    let reactivation = commands_again.iter().any(|c| match c {
        PlasticityCommand::InjectMemoryNeuronToFCL {
            is_reactivation, ..
        } => *is_reactivation,
        _ => false,
    });
    assert!(reactivation, "Expected reactivation command");
}

#[test]
fn test_insufficient_history_blocks_pattern_detection_until_ready() {
    let npu = build_npu("memory-history-test-npu");
    create_single_neuron_area(&npu, 7, "upstream");

    let service = PlasticityService::new(
        PlasticityConfig::default(),
        feagi_npu_plasticity::create_memory_stats_cache(),
        npu.clone(),
    );
    service.start();
    service.register_memory_area(
        100,
        "mem_00".to_string(),
        2,
        vec![7],
        None,
        MemoryMpMode::PatternOnly,
    );

    let upstream_neuron_id = {
        let npu_lock = npu.lock().unwrap();
        npu_lock.get_neurons_in_cortical_area(7)[0]
    };

    let burst = inject_and_burst(&npu, upstream_neuron_id, 10.0);
    service.notify_burst(burst);
    let commands = wait_for_commands(&service);
    assert!(
        commands.is_empty(),
        "No commands should be emitted with insufficient history"
    );

    let burst2 = inject_and_burst(&npu, upstream_neuron_id, 10.0);
    service.notify_burst(burst2);
    let commands_ready = wait_for_commands(&service);
    assert!(
        commands_ready
            .iter()
            .any(|c| matches!(c, PlasticityCommand::InjectMemoryNeuronToFCL { .. })),
        "Expected commands once history window is complete"
    );
}

#[test]
fn test_memory_area_temporal_depth_zero_never_detects() {
    let npu = build_npu("memory-temporal-depth-zero-npu");
    create_single_neuron_area(&npu, 7, "upstream");

    let service = PlasticityService::new(
        PlasticityConfig::default(),
        feagi_npu_plasticity::create_memory_stats_cache(),
        npu.clone(),
    );
    service.start();
    service.register_memory_area(
        100,
        "mem_00".to_string(),
        0,
        vec![7],
        None,
        MemoryMpMode::PatternOnly,
    );

    let upstream_neuron_id = {
        let npu_lock = npu.lock().unwrap();
        npu_lock.get_neurons_in_cortical_area(7)[0]
    };

    let burst = inject_and_burst(&npu, upstream_neuron_id, 10.0);
    service.notify_burst(burst);

    let commands = drain_plasticity_commands(&service);
    assert!(
        commands.is_empty(),
        "No commands expected when temporal_depth is zero"
    );
}

#[test]
fn test_memory_area_with_no_upstream_areas_emits_no_commands() {
    let npu = build_npu("memory-no-upstream-npu");
    create_single_neuron_area(&npu, 7, "upstream");

    let service = PlasticityService::new(
        PlasticityConfig::default(),
        feagi_npu_plasticity::create_memory_stats_cache(),
        npu.clone(),
    );
    service.start();
    service.register_memory_area(
        100,
        "mem_00".to_string(),
        1,
        Vec::new(),
        None,
        MemoryMpMode::PatternOnly,
    );

    let upstream_neuron_id = {
        let npu_lock = npu.lock().unwrap();
        npu_lock.get_neurons_in_cortical_area(7)[0]
    };

    let burst = inject_and_burst(&npu, upstream_neuron_id, 10.0);
    service.notify_burst(burst);

    let commands = drain_plasticity_commands(&service);
    assert!(
        commands.is_empty(),
        "No commands expected when upstream_areas is empty"
    );
}

#[test]
fn test_multi_upstream_memory_area_requires_full_history_window() {
    let npu = build_npu("memory-multi-upstream-window-npu");
    let upstream_a = create_multi_neuron_area(&npu, 7, "upstream_a", 1)[0];
    let upstream_b = create_multi_neuron_area(&npu, 8, "upstream_b", 1)[0];

    let service = PlasticityService::new(
        PlasticityConfig::default(),
        feagi_npu_plasticity::create_memory_stats_cache(),
        npu.clone(),
    );
    service.start();
    service.register_memory_area(
        100,
        "mem_00".to_string(),
        2,
        vec![7, 8],
        None,
        MemoryMpMode::PatternOnly,
    );

    let burst1 = {
        let mut npu_lock = npu.lock().unwrap();
        npu_lock.inject_sensory_with_potentials(&[
            (NeuronId(upstream_a), 10.0),
            (NeuronId(upstream_b), 10.0),
        ]);
        npu_lock.process_burst().expect("Burst failed").burst
    };
    service.notify_burst(burst1);

    let commands_first = drain_plasticity_commands(&service);
    assert!(
        commands_first.is_empty(),
        "No commands expected before temporal window is filled"
    );

    let burst2 = {
        let mut npu_lock = npu.lock().unwrap();
        npu_lock.inject_sensory_with_potentials(&[
            (NeuronId(upstream_a), 10.0),
            (NeuronId(upstream_b), 10.0),
        ]);
        npu_lock.process_burst().expect("Burst failed").burst
    };
    service.notify_burst(burst2);

    let commands_ready = wait_for_commands(&service);
    assert!(
        commands_ready
            .iter()
            .any(|c| matches!(c, PlasticityCommand::InjectMemoryNeuronToFCL { .. })),
        "Expected commands once temporal window is filled for all upstream areas"
    );
}

#[test]
fn test_late_notify_with_temporal_depth_one_misses_history() {
    let npu = build_npu("memory-late-notify-depth-one-npu");
    create_single_neuron_area(&npu, 7, "upstream");

    let service = PlasticityService::new(
        PlasticityConfig::default(),
        feagi_npu_plasticity::create_memory_stats_cache(),
        npu.clone(),
    );
    service.start();
    service.register_memory_area(
        100,
        "mem_00".to_string(),
        1,
        vec![7],
        None,
        MemoryMpMode::PatternOnly,
    );

    let upstream_neuron_id = {
        let npu_lock = npu.lock().unwrap();
        npu_lock.get_neurons_in_cortical_area(7)[0]
    };

    let burst1 = inject_and_burst(&npu, upstream_neuron_id, 10.0);
    let burst2 = inject_and_burst(&npu, upstream_neuron_id, 10.0);

    // Notify for burst1 after burst2 has already been archived.
    service.notify_burst(burst1);

    let commands = drain_plasticity_commands(&service);
    assert!(
        commands.is_empty(),
        "Expected no commands when notifying late with temporal_depth=1"
    );

    service.notify_burst(burst2);
    let commands_latest = wait_for_commands(&service);
    assert!(
        commands_latest
            .iter()
            .any(|c| matches!(c, PlasticityCommand::InjectMemoryNeuronToFCL { .. })),
        "Expected commands when notifying the latest burst with temporal_depth=1"
    );
}

#[test]
fn test_late_notify_with_temporal_depth_two_still_misses() {
    let npu = build_npu("memory-late-notify-depth-two-npu");
    create_single_neuron_area(&npu, 7, "upstream");

    let service = PlasticityService::new(
        PlasticityConfig::default(),
        feagi_npu_plasticity::create_memory_stats_cache(),
        npu.clone(),
    );
    service.start();
    service.register_memory_area(
        100,
        "mem_00".to_string(),
        2,
        vec![7],
        None,
        MemoryMpMode::PatternOnly,
    );

    let upstream_neuron_id = {
        let npu_lock = npu.lock().unwrap();
        npu_lock.get_neurons_in_cortical_area(7)[0]
    };

    let burst1 = inject_and_burst(&npu, upstream_neuron_id, 10.0);
    let _burst2 = inject_and_burst(&npu, upstream_neuron_id, 10.0);
    let _burst3 = inject_and_burst(&npu, upstream_neuron_id, 10.0);

    // Notify for burst1 after multiple newer bursts have been archived.
    service.notify_burst(burst1);

    let commands = wait_for_commands(&service);
    assert!(
        commands.is_empty(),
        "Expected no commands when notifying late with temporal_depth=2"
    );
}

#[test]
fn test_longterm_memory_converts_and_never_dies() {
    let npu = build_npu("memory-longterm-immortal-npu");
    create_single_neuron_area(&npu, 7, "upstream");

    let service = PlasticityService::new(
        PlasticityConfig::default(),
        feagi_npu_plasticity::create_memory_stats_cache(),
        npu.clone(),
    );
    service.start();

    let lifecycle_config = MemoryNeuronLifecycleConfig {
        initial_lifespan: 5,
        longterm_threshold: 5,
        lifespan_growth_rate: 1.0,
        max_reactivations: 1000,
        ..MemoryNeuronLifecycleConfig::default()
    };
    service.register_memory_area(
        100,
        "mem_00".to_string(),
        1,
        vec![7],
        Some(lifecycle_config),
        MemoryMpMode::PatternOnly,
    );

    let upstream_neuron_id = {
        let npu_lock = npu.lock().unwrap();
        npu_lock.get_neurons_in_cortical_area(7)[0]
    };

    let burst = inject_and_burst(&npu, upstream_neuron_id, 10.0);
    service.notify_burst(burst);
    let _commands = wait_for_commands(&service);
    assert!(
        wait_for_memory_neurons(&service, 1),
        "Expected memory neuron creation before long-term conversion"
    );

    // Next burst converts to long-term before any aging happens.
    let burst2 = {
        let npu_lock = npu.lock().unwrap();
        npu_lock.process_burst().expect("Burst failed").burst
    };
    service.notify_burst(burst2);
    let _commands2 = wait_for_commands(&service);

    let stats_after_conversion = service
        .get_memory_neuron_array()
        .lock()
        .unwrap()
        .get_stats();
    assert_eq!(stats_after_conversion.active_neurons, 1);
    assert_eq!(stats_after_conversion.longterm_neurons, 1);

    for _ in 0..10 {
        let burst_n = {
            let npu_lock = npu.lock().unwrap();
            npu_lock.process_burst().expect("Burst failed").burst
        };
        service.notify_burst(burst_n);
        let _ = wait_for_commands(&service);
    }

    let stats_final = service
        .get_memory_neuron_array()
        .lock()
        .unwrap()
        .get_stats();
    assert_eq!(stats_final.active_neurons, 1);
    assert_eq!(stats_final.longterm_neurons, 1);
}

/// Validate memory neuron count stalls when upstream patterns are limited.
#[test]
fn test_memory_neuron_count_stalls_with_limited_unique_patterns() {
    let npu = build_npu("memory-limited-pattern-npu");
    let upstream_neuron_ids = create_multi_neuron_area(&npu, 7, "upstream", 3);

    let service = PlasticityService::new(
        PlasticityConfig::default(),
        feagi_npu_plasticity::create_memory_stats_cache(),
        npu.clone(),
    );
    service.start();
    let lifecycle_config = MemoryNeuronLifecycleConfig {
        initial_lifespan: 9,
        lifespan_growth_rate: 9.0,
        longterm_threshold: 9,
        max_reactivations: 1000,
        ..MemoryNeuronLifecycleConfig::default()
    };
    service.register_memory_area(
        100,
        "mem_00".to_string(),
        1,
        vec![7],
        Some(lifecycle_config),
        MemoryMpMode::PatternOnly,
    );

    let sequence = [0usize, 1, 2, 0, 1, 2, 0, 1, 2, 0];
    for idx in sequence {
        let neuron_id = upstream_neuron_ids[idx];
        let burst = inject_and_burst(&npu, neuron_id, 10.0);
        service.notify_burst(burst);
        let commands = wait_for_commands(&service);
        apply_plasticity_commands(&npu, &commands);
    }

    let array_stats = service
        .get_memory_neuron_array()
        .lock()
        .unwrap()
        .get_stats();
    assert_eq!(array_stats.active_neurons, 3);

    let stats = service.get_stats();
    assert_eq!(stats.memory_neurons_created, 3);
}

#[test]
fn test_memory_replay_injects_twin_area() {
    use feagi_brain_development::models::CorticalAreaExt;
    use feagi_brain_development::ConnectomeManager;
    use feagi_structures::genomic::cortical_area::{
        CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID,
        IOCorticalAreaConfigurationFlag, MemoryCorticalType,
    };

    let npu = build_npu("memory-replay-twin-npu");
    let mut manager = ConnectomeManager::new_for_testing_with_npu(Arc::clone(&npu));
    manager.setup_core_morphologies_for_testing();

    let src_id = CorticalID::try_from_bytes(b"csrc0002").unwrap();
    let mem_id = CorticalID::try_from_bytes(b"mmem0002").unwrap();

    let src_area = CorticalArea::new(
        src_id,
        0,
        "Source Area".to_string(),
        CorticalAreaDimensions::new(2, 2, 1).unwrap(),
        (0, 0, 0).into(),
        CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean),
    )
    .unwrap();
    manager.add_cortical_area(src_area).unwrap();
    manager.create_neurons_for_area(&src_id).unwrap();

    let mut mem_area = CorticalArea::new(
        mem_id,
        0,
        "Memory Area".to_string(),
        CorticalAreaDimensions::new(2, 2, 1).unwrap(),
        (0, 0, 0).into(),
        CorticalAreaType::Memory(MemoryCorticalType::Memory),
    )
    .unwrap();
    mem_area
        .properties
        .insert("is_mem_type".to_string(), serde_json::json!(true));
    mem_area
        .properties
        .insert("temporal_depth".to_string(), serde_json::json!(1));
    manager.add_cortical_area(mem_area).unwrap();

    let mapping_data = vec![serde_json::json!({
        "morphology_id": "episodic_memory",
        "morphology_scalar": 1,
        "postSynapticCurrent_multiplier": 1.0,
    })];
    manager
        .update_cortical_mapping(&src_id, &mem_id, mapping_data)
        .unwrap();
    manager
        .regenerate_synapses_for_mapping(&src_id, &mem_id)
        .unwrap();

    let memory_area_idx = manager.get_cortical_idx(&mem_id).unwrap();
    let upstream_idx = manager.get_cortical_idx(&src_id).unwrap();
    let twin_id = manager
        .get_memory_twin_for_upstream_idx(memory_area_idx, upstream_idx)
        .expect("Expected twin area for replay");
    let twin_idx = manager.get_cortical_idx(&twin_id).unwrap();

    let service = PlasticityService::new(
        PlasticityConfig::default(),
        feagi_npu_plasticity::create_memory_stats_cache(),
        npu.clone(),
    );
    service.start();
    service.register_memory_area(
        memory_area_idx,
        "mem_00".to_string(),
        1,
        vec![upstream_idx],
        None,
        MemoryMpMode::PatternOnly,
    );

    let upstream_neuron_id = {
        let npu_lock = npu.lock().unwrap();
        npu_lock.get_neurons_in_cortical_area(upstream_idx)[0]
    };
    let burst = inject_and_burst(&npu, upstream_neuron_id, 10.0);
    service.notify_burst(burst);

    let commands = wait_for_commands(&service);
    let replay_frames = commands
        .iter()
        .find_map(|cmd| match cmd {
            PlasticityCommand::InjectMemoryNeuronToFCL { replay_frames, .. } => {
                Some(replay_frames.clone())
            }
            _ => None,
        })
        .expect("Expected replay frames from memory command");
    assert!(
        !replay_frames.is_empty(),
        "Replay frames should not be empty"
    );

    let max_offset = replay_frames
        .iter()
        .map(|frame| frame.offset)
        .max()
        .unwrap_or(0);

    let mut twin_fired = false;
    for offset in 0..=max_offset {
        let coords: Vec<(u32, u32, u32)> = replay_frames
            .iter()
            .filter(|frame| frame.offset == offset)
            .flat_map(|frame| frame.coords.iter().copied())
            .collect();

        let mut npu_lock = npu.lock().unwrap();
        if !coords.is_empty() {
            let potential = manager
                .get_cortical_area(&twin_id)
                .map(|area| area.firing_threshold() + area.firing_threshold_increment())
                .unwrap_or(1.5);
            let xyzp_data: Vec<(u32, u32, u32, f32)> = coords
                .iter()
                .map(|(x, y, z)| (*x, *y, *z, potential))
                .collect();
            npu_lock.inject_sensory_xyzp_by_id(&twin_id, &xyzp_data);
        }

        let result = npu_lock.process_burst().expect("Burst failed");
        if result
            .fired_neurons
            .iter()
            .any(|id| npu_lock.get_neuron_cortical_area(id.0) == Some(twin_idx))
        {
            twin_fired = true;
        }
    }

    assert!(twin_fired, "Expected replay to activate the twin area");
}

/// Synapse inspector APIs resolve peer `source_cortical_idx` via [`ConnectomeManager::get_neuron_cortical_idx_opt`].
/// Memory neuron global ids must use the plasticity [`MemoryNeuronArray`], not dense [`NeuronArray`] indices.
#[test]
fn test_connectome_resolves_memory_neuron_cortical_idx_for_inspector_peers() {
    let npu = build_npu("connectome-memory-cortical-idx-inspector");
    create_single_neuron_area(&npu, 7, "upstream");

    let cache = feagi_npu_plasticity::create_memory_stats_cache();
    let mut executor =
        AsyncPlasticityExecutor::new(PlasticityConfig::default(), cache, npu.clone());
    PlasticityExecutor::register_memory_area(
        &executor,
        100,
        "mem_00".to_string(),
        1,
        vec![7],
        None,
        MemoryMpMode::PatternOnly,
    );
    executor.start();

    let exec_arc = Arc::new(Mutex::new(executor));
    let mut manager = ConnectomeManager::new_for_testing_with_npu(npu.clone());
    manager.set_plasticity_executor(Arc::clone(&exec_arc));

    let upstream_neuron_id = {
        let npu_lock = npu.lock().unwrap();
        npu_lock.get_neurons_in_cortical_area(7)[0]
    };
    let burst = inject_and_burst(&npu, upstream_neuron_id, 10.0);
    PlasticityExecutor::notify_burst(&*exec_arc.lock().unwrap(), burst);

    let commands = wait_for_executor_commands(&exec_arc);
    assert!(
        commands
            .iter()
            .any(|c| matches!(c, PlasticityCommand::InjectMemoryNeuronToFCL { .. })),
        "Expected InjectMemoryNeuronToFCL command"
    );
    apply_plasticity_commands(&npu, &commands);

    let memory_nid = commands
        .iter()
        .find_map(|c| match c {
            PlasticityCommand::InjectMemoryNeuronToFCL { neuron_id, .. } => Some(*neuron_id),
            _ => None,
        })
        .expect("Expected memory neuron id in plasticity commands");

    assert!(
        feagi_npu_plasticity::NeuronIdManager::is_memory_neuron_id(memory_nid),
        "Sanity: plasticity should allocate a memory-range neuron id"
    );
    assert_eq!(
        manager.get_neuron_cortical_idx_opt(memory_nid as u64),
        Some(100u32),
        "Inspector peer resolution must map memory neuron id to its memory cortical index"
    );
}

#[test]
fn test_mp_learning_enabled_captures_membrane_potentials_in_replay_frames() {
    let npu = build_npu("memory-mp-learning-npu");
    create_single_neuron_area(&npu, 7, "upstream");

    let service = PlasticityService::new(
        PlasticityConfig::default(),
        feagi_npu_plasticity::create_memory_stats_cache(),
        npu.clone(),
    );
    service.start();
    service.register_memory_area(
        100,
        "mem_00".to_string(),
        1,
        vec![7],
        None,
        MemoryMpMode::MpLearning,
    );

    let upstream_neuron_id = {
        let npu_lock = npu.lock().unwrap();
        npu_lock.get_neurons_in_cortical_area(7)[0]
    };

    let burst = inject_and_burst(&npu, upstream_neuron_id, 42.0);
    service.notify_burst(burst);

    let commands = wait_for_commands(&service);
    let replay_frames = commands
        .iter()
        .find_map(|cmd| match cmd {
            PlasticityCommand::InjectMemoryNeuronToFCL { replay_frames, .. } => {
                Some(replay_frames.clone())
            }
            _ => None,
        })
        .expect("Expected replay frames from memory command");

    assert!(
        !replay_frames.is_empty(),
        "Replay frames should not be empty"
    );
    let frame = &replay_frames[0];
    assert!(
        frame.membrane_potentials.is_some(),
        "MP learning enabled should produce membrane_potentials in replay frames"
    );
    let mps = frame.membrane_potentials.as_ref().unwrap();
    assert_eq!(
        mps.len(),
        frame.coords.len(),
        "membrane_potentials length must match coords length"
    );
    assert!(
        mps[0] > 0.0,
        "Stored membrane potential should be positive (injected 42.0)"
    );
}

#[test]
fn test_mp_learning_disabled_does_not_capture_membrane_potentials() {
    let npu = build_npu("memory-mp-disabled-npu");
    create_single_neuron_area(&npu, 7, "upstream");

    let service = PlasticityService::new(
        PlasticityConfig::default(),
        feagi_npu_plasticity::create_memory_stats_cache(),
        npu.clone(),
    );
    service.start();
    service.register_memory_area(
        100,
        "mem_00".to_string(),
        1,
        vec![7],
        None,
        MemoryMpMode::PatternOnly,
    );

    let upstream_neuron_id = {
        let npu_lock = npu.lock().unwrap();
        npu_lock.get_neurons_in_cortical_area(7)[0]
    };

    let burst = inject_and_burst(&npu, upstream_neuron_id, 42.0);
    service.notify_burst(burst);

    let commands = wait_for_commands(&service);
    let replay_frames = commands
        .iter()
        .find_map(|cmd| match cmd {
            PlasticityCommand::InjectMemoryNeuronToFCL { replay_frames, .. } => {
                Some(replay_frames.clone())
            }
            _ => None,
        })
        .expect("Expected replay frames from memory command");

    assert!(
        !replay_frames.is_empty(),
        "Replay frames should not be empty"
    );
    let frame = &replay_frames[0];
    assert!(
        frame.membrane_potentials.is_none(),
        "MP learning disabled should NOT produce membrane_potentials"
    );
}

#[test]
fn test_mp_ema_averaging_on_reactivation() {
    let npu = build_npu("memory-mp-ema-npu");
    create_single_neuron_area(&npu, 7, "upstream");

    let service = PlasticityService::new(
        PlasticityConfig::default(),
        feagi_npu_plasticity::create_memory_stats_cache(),
        npu.clone(),
    );
    service.start();
    service.register_memory_area(
        100,
        "mem_00".to_string(),
        1,
        vec![7],
        None,
        MemoryMpMode::MpLearning,
    );

    let upstream_neuron_id = {
        let npu_lock = npu.lock().unwrap();
        npu_lock.get_neurons_in_cortical_area(7)[0]
    };

    // First presentation with MP=10.0
    let burst1 = inject_and_burst(&npu, upstream_neuron_id, 10.0);
    service.notify_burst(burst1);
    let commands1 = wait_for_commands(&service);
    apply_plasticity_commands(&npu, &commands1);

    let first_mp = commands1
        .iter()
        .find_map(|cmd| match cmd {
            PlasticityCommand::InjectMemoryNeuronToFCL { replay_frames, .. } => replay_frames
                .first()
                .and_then(|f| f.membrane_potentials.as_ref())
                .and_then(|mps| mps.first().copied()),
            _ => None,
        })
        .expect("First presentation should have MP");

    // Second presentation with MP=20.0 -- should trigger reactivation with EMA averaging
    let burst2 = inject_and_burst(&npu, upstream_neuron_id, 20.0);
    service.notify_burst(burst2);
    let commands2 = wait_for_commands(&service);

    let reactivation_mp = commands2
        .iter()
        .find_map(|cmd| match cmd {
            PlasticityCommand::InjectMemoryNeuronToFCL {
                replay_frames,
                is_reactivation,
                ..
            } if *is_reactivation => replay_frames
                .first()
                .and_then(|f| f.membrane_potentials.as_ref())
                .and_then(|mps| mps.first().copied()),
            _ => None,
        })
        .expect("Reactivation should have averaged MP");

    // EMA: (first_mp + 20.0) / 2.0
    let expected = (first_mp + 20.0) / 2.0;
    assert!(
        (reactivation_mp - expected).abs() < 0.01,
        "EMA averaging failed: got {} expected {} (first_mp={})",
        reactivation_mp,
        expected,
        first_mp
    );
}

/// Pattern-only memory replay must force-fire twin voxels whose LIF threshold
/// is higher than the old fixed 1.0 inject (RGB-style Y threshold ramps).
#[test]
fn test_mp_learning_off_force_fires_high_threshold_twin() {
    let npu = build_npu("memory-force-fire-high-threshold-twin");
    let upstream_idx = 7u32;
    let memory_idx = 100u32;
    let twin_idx = 8u32;

    let (upstream_ids, twin_high_id) = {
        let mut npu_lock = npu.lock().unwrap();
        npu_lock.register_cortical_area(upstream_idx, "upstream".to_string());
        npu_lock.register_cortical_area(memory_idx, "memory".to_string());
        npu_lock.register_cortical_area(twin_idx, "twin".to_string());
        npu_lock
            .create_cortical_area_neurons(
                upstream_idx,
                1,
                2,
                1,
                1,
                1.0,
                0.0,
                10.0,
                0.0,
                f32::MAX,
                0.0,
                0.0,
                0.0,
                0,
                0,
                1.0,
                0,
                0,
                false,
            )
            .expect("Failed to create upstream neurons");
        npu_lock
            .create_cortical_area_neurons(
                twin_idx,
                1,
                2,
                1,
                1,
                1.0,
                0.0,
                30.0,
                0.0,
                f32::MAX,
                0.0,
                0.0,
                0.0,
                0,
                0,
                1.0,
                0,
                0,
                false,
            )
            .expect("Failed to create twin neurons");
        npu_lock
            .configure_fire_ledger_window(twin_idx, 1)
            .expect("Failed to configure twin fire ledger");
        npu_lock.register_memory_twin_mapping(memory_idx, upstream_idx, twin_idx, 1.0);

        let upstream_ids = npu_lock.get_neurons_in_cortical_area(upstream_idx);
        let twin_high_id = npu_lock
            .get_neurons_in_cortical_area(twin_idx)
            .into_iter()
            .find(|id| npu_lock.get_neuron_coordinates(*id) == Some((0, 1, 0)))
            .expect("Missing twin neuron at (0,1,0)");
        (upstream_ids, twin_high_id)
    };
    assert_eq!(upstream_ids.len(), 2);

    let service = PlasticityService::new(
        PlasticityConfig::default(),
        feagi_npu_plasticity::create_memory_stats_cache(),
        npu.clone(),
    );
    service.start();
    service.register_memory_area(
        memory_idx,
        "mem_00".to_string(),
        1,
        vec![upstream_idx],
        None,
        MemoryMpMode::PatternOnly,
    );

    let burst = {
        let mut npu_lock = npu.lock().unwrap();
        let injections: Vec<(NeuronId, f32)> = upstream_ids
            .iter()
            .map(|id| (NeuronId(*id), 50.0))
            .collect();
        npu_lock.inject_sensory_with_potentials(&injections);
        npu_lock.process_burst().expect("Burst failed").burst
    };
    service.notify_burst(burst);

    let commands = wait_for_commands(&service);
    apply_plasticity_commands(&npu, &commands);

    let replay_has_high_coord = commands.iter().any(|cmd| match cmd {
        PlasticityCommand::InjectMemoryNeuronToFCL { replay_frames, .. } => replay_frames
            .iter()
            .any(|frame| frame.coords.contains(&(0, 1, 0)) && frame.membrane_potentials.is_none()),
        _ => false,
    });
    assert!(
        replay_has_high_coord,
        "Expected pattern-only replay frames to include twin coord (0,1,0)"
    );

    {
        let npu_lock = npu.lock().unwrap();
        let memory_fire = npu_lock.process_burst().expect("Memory fire burst failed");
        let replay_burst = npu_lock.process_burst().expect("Replay burst failed");
        assert_eq!(replay_burst.burst, memory_fire.burst + 1);

        let window = npu_lock
            .get_fire_ledger_dense_window_bitmaps(twin_idx, replay_burst.burst, 1)
            .expect("Missing FireLedger window for twin");
        assert!(
            window.iter().any(|(_, bm)| bm.contains(twin_high_id)),
            "Expected pattern-only replay to force-fire high-threshold twin voxel (0,1,0)"
        );
    }
}

// ---------------------------------------------------------------------------
// Change-based MP encoding (mp_differential / mp_ratio)
// ---------------------------------------------------------------------------

/// Memory neuron injection observed in one plasticity pass.
#[derive(Debug, Clone, PartialEq)]
struct ObservedInjection {
    neuron_id: u32,
    is_reactivation: bool,
    replay_frame_count: usize,
}

fn observed_injection(commands: &[PlasticityCommand]) -> Option<ObservedInjection> {
    commands.iter().find_map(|cmd| match cmd {
        PlasticityCommand::InjectMemoryNeuronToFCL {
            neuron_id,
            is_reactivation,
            replay_frames,
            ..
        } => Some(ObservedInjection {
            neuron_id: *neuron_id,
            is_reactivation: *is_reactivation,
            replay_frame_count: replay_frames.len(),
        }),
        _ => None,
    })
}

/// Build a change-mode service over one single-neuron upstream area (idx 7).
fn change_mode_service(
    tag: &'static str,
    temporal_depth: u32,
    encoding: MpChangeEncoding,
) -> (Arc<TracingMutex<DynamicNPU>>, PlasticityService, u32) {
    let npu = build_npu(tag);
    create_single_neuron_area(&npu, 7, "upstream");
    let service = PlasticityService::new(
        PlasticityConfig::default(),
        feagi_npu_plasticity::create_memory_stats_cache(),
        npu.clone(),
    );
    service.start();
    assert!(service.register_memory_area(
        100,
        "mem_00".to_string(),
        temporal_depth,
        vec![7],
        None,
        MemoryMpMode::Change(encoding),
    ));
    let upstream_neuron_id = {
        let npu_lock = npu.lock().unwrap();
        npu_lock.get_neurons_in_cortical_area(7)[0]
    };
    (npu, service, upstream_neuron_id)
}

/// Fire the upstream neuron at each potential in turn (0.0 = stay silent), then
/// run plasticity once on the last burst.
fn present_sequence(
    npu: &Arc<TracingMutex<DynamicNPU>>,
    service: &PlasticityService,
    neuron_id: u32,
    potentials: &[f32],
) -> Vec<PlasticityCommand> {
    let mut last_burst = 0;
    for &potential in potentials {
        last_burst = if potential > 0.0 {
            inject_and_burst(npu, neuron_id, potential)
        } else {
            npu.lock()
                .unwrap()
                .process_burst()
                .expect("Burst failed")
                .burst
        };
    }
    service.notify_burst(last_burst);
    wait_for_commands(service)
}

/// Archived fire-time MP of a neuron at a burst, so tests compare against what
/// the encoder actually sees rather than the injected value.
fn archived_mp(npu: &Arc<TracingMutex<DynamicNPU>>, neuron_id: u32, burst: u64) -> Option<f32> {
    let npu_lock = npu.lock().unwrap();
    let window = npu_lock
        .get_fire_ledger_dense_window_mp(7, burst, 1)
        .expect("MP archival should be enabled for upstream area");
    window[0].1.get(&neuron_id).copied()
}

#[test]
fn test_mp_differential_same_change_at_different_levels_reuses_memory_neuron() {
    let (npu, service, nid) = change_mode_service(
        "mp-differential-reuse",
        2,
        MpChangeEncoding::Differential { quantization: 1.0 },
    );

    let first = observed_injection(&present_sequence(&npu, &service, nid, &[2.0, 4.0]))
        .expect("2 -> 4 should form a memory neuron");
    assert!(!first.is_reactivation);
    assert_eq!(
        first.replay_frame_count, 0,
        "change encoding must not replay"
    );

    let second = observed_injection(&present_sequence(&npu, &service, nid, &[7.0, 9.0]))
        .expect("7 -> 9 should match the 2 -> 4 memory");
    assert_eq!(second.neuron_id, first.neuron_id);
    assert!(second.is_reactivation);
    assert_eq!(second.replay_frame_count, 0);

    let reversed = observed_injection(&present_sequence(&npu, &service, nid, &[9.0, 7.0]))
        .expect("9 -> 7 should form its own memory neuron");
    assert_ne!(reversed.neuron_id, first.neuron_id);
    assert!(!reversed.is_reactivation);
}

#[test]
fn test_mp_differential_archived_mps_follow_injected_potentials() {
    let (npu, service, nid) = change_mode_service(
        "mp-differential-archive",
        2,
        MpChangeEncoding::Differential { quantization: 1.0 },
    );
    let b1 = inject_and_burst(&npu, nid, 2.0);
    let b2 = inject_and_burst(&npu, nid, 4.0);
    let (mp1, mp2) = (archived_mp(&npu, nid, b1), archived_mp(&npu, nid, b2));
    assert!(
        mp1.is_some() && mp2.is_some(),
        "fired upstream MPs must be archived for change encoding"
    );
    assert!(((mp2.unwrap() - mp1.unwrap()) - 2.0).abs() < 1e-4);
    service.notify_burst(b2);
    assert!(observed_injection(&wait_for_commands(&service)).is_some());
}

#[test]
fn test_mp_differential_counts_missing_neuron_as_zero() {
    let (npu, service, nid) = change_mode_service(
        "mp-differential-missing",
        2,
        MpChangeEncoding::Differential { quantization: 1.0 },
    );
    // Silent then firing at 3: the change is 0 -> 3, not ignored.
    let appeared = observed_injection(&present_sequence(&npu, &service, nid, &[0.0, 3.0]))
        .expect("0 -> 3 is a differential change");
    // Firing at 3 then silent: 3 -> 0 is a different change.
    let vanished = observed_injection(&present_sequence(&npu, &service, nid, &[3.0, 0.0]))
        .expect("3 -> 0 is a differential change");
    assert_ne!(appeared.neuron_id, vanished.neuron_id);
}

#[test]
fn test_mp_ratio_same_growth_at_different_scales_reuses_memory_neuron() {
    let (npu, service, nid) = change_mode_service(
        "mp-ratio-reuse",
        2,
        MpChangeEncoding::Ratio {
            quantization_percent: 20.0,
        },
    );

    let doubling = observed_injection(&present_sequence(&npu, &service, nid, &[2.0, 4.0]))
        .expect("2 -> 4 should form a memory neuron");
    assert_eq!(
        doubling.replay_frame_count, 0,
        "change encoding must not replay"
    );

    let doubling_again = observed_injection(&present_sequence(&npu, &service, nid, &[7.0, 14.0]))
        .expect("7 -> 14 should match 2 -> 4");
    assert_eq!(doubling_again.neuron_id, doubling.neuron_id);
    assert!(doubling_again.is_reactivation);

    let smaller_growth = observed_injection(&present_sequence(&npu, &service, nid, &[7.0, 9.0]))
        .expect("7 -> 9 should form its own memory neuron");
    assert_ne!(smaller_growth.neuron_id, doubling.neuron_id);
}

#[test]
fn test_mp_ratio_ignores_steps_that_are_not_positive_to_positive() {
    let (npu, service, nid) = change_mode_service(
        "mp-ratio-ignore",
        2,
        MpChangeEncoding::Ratio {
            quantization_percent: 20.0,
        },
    );
    for sequence in [[0.0, 3.0], [3.0, 0.0]] {
        let commands = present_sequence(&npu, &service, nid, &sequence);
        assert!(
            observed_injection(&commands).is_none(),
            "{:?} has no positive-to-positive step and must not form a memory",
            sequence
        );
    }
}

#[test]
fn test_change_mode_disabled_below_temporal_depth_two() {
    let (_npu, service, _nid) = change_mode_service(
        "mp-change-depth-one",
        1,
        MpChangeEncoding::Differential { quantization: 1.0 },
    );
    assert_eq!(
        service.memory_area_mp_mode(100),
        Some(MemoryMpMode::PatternOnly)
    );
}

/// Drain until `expected` memory-neuron injections arrive (areas may land in separate drains).
fn wait_for_injections(service: &PlasticityService, expected: usize) -> Vec<(u32, u32, bool)> {
    let mut injections = Vec::new();
    for _ in 0..10_000 {
        for cmd in service.drain_commands() {
            if let PlasticityCommand::InjectMemoryNeuronToFCL {
                neuron_id,
                area_idx,
                is_reactivation,
                ..
            } = cmd
            {
                injections.push((area_idx, neuron_id, is_reactivation));
            }
        }
        if injections.len() >= expected {
            break;
        }
        std::thread::yield_now();
    }
    injections.sort_unstable();
    injections
}

#[test]
fn test_memory_areas_sharing_upstream_pattern_keep_independent_neurons() {
    let npu = build_npu("shared-upstream-independent-neurons");
    create_single_neuron_area(&npu, 7, "upstream");
    let service = PlasticityService::new(
        PlasticityConfig::default(),
        feagi_npu_plasticity::create_memory_stats_cache(),
        npu.clone(),
    );
    service.start();
    for idx in [100u32, 101] {
        assert!(service.register_memory_area(
            idx,
            format!("mem_{idx}"),
            1,
            vec![7],
            None,
            MemoryMpMode::PatternOnly,
        ));
    }
    let nid = npu.lock().unwrap().get_neurons_in_cortical_area(7)[0];

    service.notify_burst(inject_and_burst(&npu, nid, 5.0));
    let first = wait_for_injections(&service, 2);
    assert_eq!(first.len(), 2, "each area forms a memory: {first:?}");
    assert_eq!((first[0].0, first[1].0), (100, 101));
    assert_ne!(
        first[0].1, first[1].1,
        "same hash, distinct neuron identities"
    );
    assert!(first.iter().all(|(_, _, reactivation)| !reactivation));

    service.notify_burst(inject_and_burst(&npu, nid, 5.0));
    let second = wait_for_injections(&service, 2);
    assert_eq!(
        second,
        vec![(100, first[0].1, true), (101, first[1].1, true)],
        "each area reactivates only its own neuron"
    );

    for idx in [100u32, 101] {
        let runtime = service.memory_cortical_area_runtime_info(idx);
        assert_eq!(runtime.short_term_neuron_count, 1, "area {idx}");
    }
    assert_eq!(service.reset_memory_neurons_in_area(100), 1);
    assert_eq!(
        service
            .memory_cortical_area_runtime_info(101)
            .short_term_neuron_count,
        1,
        "resetting one area must not touch the other"
    );
}

#[test]
fn test_change_mode_rejects_invalid_quantization() {
    let npu = build_npu("mp-change-invalid");
    let service = PlasticityService::new(
        PlasticityConfig::default(),
        feagi_npu_plasticity::create_memory_stats_cache(),
        npu,
    );
    assert!(!service.register_memory_area(
        100,
        "mem_00".to_string(),
        2,
        vec![7],
        None,
        MemoryMpMode::Change(MpChangeEncoding::Ratio {
            quantization_percent: 0.0
        }),
    ));
    assert_eq!(service.memory_area_mp_mode(100), None);
}
