// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

//! The `randomizer` connectivity rule through ConnectomeManager: it creates synapses, and the
//! draw is repeatable from the seed stored on the rule.

use feagi_brain_development::{ConnectomeManager, CorticalArea, CorticalID};
use feagi_evolutionary::{Morphology, MorphologyParameters, MorphologyType};
use feagi_npu_burst_engine::{RustNPU, TracingMutex};
use feagi_structures::genomic::cortical_area::{
    CorticalAreaDimensions, CorticalAreaType, CustomCorticalType,
};
use serde_json::json;
use std::sync::Arc;

type Voxel = (u32, u32, u32);

fn new_manager() -> ConnectomeManager {
    let runtime = feagi_npu_runtime::StdRuntime;
    let backend = feagi_npu_burst_engine::backend::CPUBackend::new();
    let npu = RustNPU::new(runtime, backend, 1_000_000, 10_000_000, 10).expect("npu");
    let npu = Arc::new(TracingMutex::new(
        feagi_npu_burst_engine::DynamicNPU::F32(npu),
        "TestNPU",
    ));
    let mut manager = ConnectomeManager::new_for_testing_with_npu(npu);
    manager.setup_core_morphologies_for_testing();
    manager.upsert_morphology(
        "randomizer".to_string(),
        Morphology {
            morphology_type: MorphologyType::Functions,
            parameters: MorphologyParameters::Functions {},
            class: "core".to_string(),
        },
    );
    manager
}

fn add_area(
    manager: &mut ConnectomeManager,
    tag: &[u8; 8],
    dims: (u32, u32, u32),
    idx: u32,
    neurons_per_voxel: usize,
) -> CorticalID {
    let id = CorticalID::try_from_bytes(tag).unwrap();
    let area = CorticalArea::new(
        id,
        idx,
        format!("Area {idx}"),
        CorticalAreaDimensions::new(dims.0, dims.1, dims.2).unwrap(),
        (0, 0, 0).into(),
        CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
    )
    .unwrap();
    manager.add_cortical_area(area).unwrap();
    for z in 0..dims.2 {
        for y in 0..dims.1 {
            for x in 0..dims.0 {
                for _ in 0..neurons_per_voxel {
                    manager
                        .add_neuron(&id, x, y, z, 1.0, 1.0, 0.1, 0.0, 0, 2, 1.0, 3, 5, false)
                        .unwrap();
                }
            }
        }
    }
    id
}

/// Two areas (`src` 8x8x1, `dst` 8x8x1) with one `randomizer` mapping `src -> dst`.
fn build(
    seed: Option<u64>,
    attractivity: u32,
    src_neurons_per_voxel: usize,
) -> (ConnectomeManager, CorticalID, CorticalID) {
    let mut manager = new_manager();
    let src = add_area(
        &mut manager,
        b"csrc0001",
        (8, 8, 1),
        0,
        src_neurons_per_voxel,
    );
    let dst = add_area(&mut manager, b"cdst0001", (8, 8, 1), 1, 1);
    let mut rule = json!({
        "morphology_id": "randomizer",
        "postSynapticCurrent_multiplier": 1.0,
        "synapse_attractivity": attractivity,
    });
    if let Some(seed) = seed {
        rule["seed"] = json!(seed);
    }
    manager
        .update_cortical_mapping(&src, &dst, vec![rule])
        .unwrap();
    manager.regenerate_synapses_for_mapping(&src, &dst).unwrap();
    (manager, src, dst)
}

/// Every (source voxel, destination voxel) synapse from `src` into `dst`, sorted.
fn synapse_list(
    manager: &ConnectomeManager,
    src: &CorticalID,
    dst: &CorticalID,
) -> Vec<(Voxel, Voxel)> {
    let dst_idx = manager.get_cortical_idx(dst);
    let mut list = Vec::new();
    for nid in manager.get_neurons_in_area(src) {
        let from = manager.get_neuron_coordinates(nid);
        for (target, _, _, _) in manager.get_outgoing_synapses(nid) {
            if manager.get_neuron_cortical_idx_opt(target as u64) == dst_idx {
                list.push((from, manager.get_neuron_coordinates(target as u64)));
            }
        }
    }
    list.sort_unstable();
    list
}

fn stored_seed(manager: &ConnectomeManager, src: &CorticalID, dst: &CorticalID) -> Option<u64> {
    let rule = &manager.get_cortical_area(src).unwrap().properties["cortical_mapping_dst"]
        [dst.as_base_64()][0];
    feagi_evolutionary::rule_seed(rule.as_object().unwrap())
}

#[test]
fn same_seed_builds_identical_non_empty_lists_of_source_count() {
    let (first, src_a, dst_a) = build(Some(1234), 100, 1);
    let (second, src_b, dst_b) = build(Some(1234), 100, 1);
    let a = synapse_list(&first, &src_a, &dst_a);
    let b = synapse_list(&second, &src_b, &dst_b);
    assert_eq!(
        a.len(),
        64,
        "one synapse per source neuron at attractivity 100"
    );
    assert_eq!(a, b, "same seed gives the same (src, dst) list");
    let distinct_destinations: std::collections::HashSet<_> = a.iter().map(|(_, d)| *d).collect();
    assert!(distinct_destinations.len() > 20, "destinations are spread");
}

#[test]
fn attractivity_scales_the_count() {
    let (zero, src, dst) = build(Some(5), 0, 1);
    assert_eq!(synapse_list(&zero, &src, &dst).len(), 0);
    let (half, src, dst) = build(Some(5), 50, 1);
    let kept = synapse_list(&half, &src, &dst).len();
    assert!((20..=44).contains(&kept), "kept {kept} of 64 at 50%");
}

#[test]
fn different_seed_gives_a_different_list() {
    let (first, src_a, dst_a) = build(Some(1), 100, 1);
    let (second, src_b, dst_b) = build(Some(2), 100, 1);
    assert_ne!(
        synapse_list(&first, &src_a, &dst_a),
        synapse_list(&second, &src_b, &dst_b)
    );
}

#[test]
fn neurons_sharing_a_voxel_draw_separately() {
    let (manager, src, dst) = build(Some(77), 100, 2);
    let list = synapse_list(&manager, &src, &dst);
    assert_eq!(list.len(), 128, "one synapse per source neuron");
    // If both neurons of a voxel reused one draw, every voxel's two entries would match.
    let mut differing = 0;
    for pair in list.chunks(2) {
        if pair[0].1 != pair[1].1 {
            differing += 1;
        }
    }
    assert!(
        differing > 32,
        "only {differing} of 64 voxels drew twice differently"
    );
}

#[test]
fn editing_another_mapping_leaves_the_randomizer_list_unchanged() {
    let (mut manager, src, dst) = build(Some(4242), 100, 1);
    let before = synapse_list(&manager, &src, &dst);
    assert_eq!(before.len(), 64);

    let other = add_area(&mut manager, b"cdst0002", (8, 8, 1), 2, 1);
    for weight in [1.0, 2.0] {
        manager
            .update_cortical_mapping(
                &src,
                &other,
                vec![json!({
                    "morphology_id": "projector",
                    "postSynapticCurrent_multiplier": weight,
                    "synapse_attractivity": 100,
                })],
            )
            .unwrap();
        manager
            .regenerate_synapses_for_mapping(&src, &other)
            .unwrap();
    }
    assert_eq!(before, synapse_list(&manager, &src, &dst));

    // Rebuilding the randomizer mapping itself from its stored rule repeats the draw.
    manager.regenerate_synapses_for_mapping(&src, &dst).unwrap();
    assert_eq!(before, synapse_list(&manager, &src, &dst));
}

#[test]
fn rule_without_seed_gets_one_when_stored() {
    let (manager, src, dst) = build(None, 100, 1);
    let seed = stored_seed(&manager, &src, &dst).expect("seed stored on the rule");
    assert!(seed <= feagi_evolutionary::MAX_GENERATED_RULE_SEED);
    assert_eq!(synapse_list(&manager, &src, &dst).len(), 64);
}
