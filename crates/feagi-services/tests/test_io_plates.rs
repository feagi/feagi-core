// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

//! IO plate service operations: assignment, reuse, owner guard, unlock, anchors, genome
//! persistence round trip, and the non-replayable ledger entries each mutation records.

use std::sync::Arc;

use feagi_brain_development::ConnectomeManager;
use feagi_npu_burst_engine::backend::CPUBackend;
use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
use feagi_npu_runtime::StdRuntime;
use feagi_services::change_ledger::{
    ChangeLedger, ChangeLedgerConfig, GenomeChangeOperation, RecordingConnectomeService,
};
use feagi_services::impls::genome_service_impl::sync_runtime_genome_from_connectome;
use feagi_services::types::ServiceError;
use feagi_services::{ConnectomeService, ConnectomeServiceImpl};
use feagi_structures::genomic::cortical_area::{
    CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
    IOCorticalAreaConfigurationFlag,
};
use feagi_structures::genomic::io_plates::{raw_io_plate_id, IO_PLATE_SLOT_SPACING};
use parking_lot::RwLock;

fn io_id(is_input: bool, group: u16) -> CorticalID {
    IOCorticalAreaConfigurationFlag::Boolean.as_io_cortical_id(
        is_input,
        *b"tst",
        group.into(),
        0u8.into(),
    )
}

fn area(id: CorticalID, name: &str, x: i32, kind: CorticalAreaType) -> CorticalArea {
    CorticalArea::new(
        id,
        0,
        name.to_string(),
        CorticalAreaDimensions::new(2, 1, 1).unwrap(),
        (x, 0, 0).into(),
        kind,
    )
    .unwrap()
}

fn io_area(is_input: bool, group: u16, x: i32) -> CorticalArea {
    let kind = if is_input {
        CorticalAreaType::BrainInput(IOCorticalAreaConfigurationFlag::Boolean)
    } else {
        CorticalAreaType::BrainOutput(IOCorticalAreaConfigurationFlag::Boolean)
    };
    area(io_id(is_input, group), &format!("io{group}"), x, kind)
}

struct Rig {
    manager: Arc<RwLock<ConnectomeManager>>,
    genome: Arc<RwLock<Option<feagi_evolutionary::RuntimeGenome>>>,
    ledger: Arc<ChangeLedger>,
    inner: Arc<ConnectomeServiceImpl>,
    svc: RecordingConnectomeService,
    ids: Vec<String>,
    custom: String,
}

fn rig() -> Rig {
    let npu = Arc::new(TracingMutex::new(
        DynamicNPU::F32(RustNPU::new(StdRuntime, CPUBackend::new(), 10_000, 10_000, 10).unwrap()),
        "IoPlateNPU",
    ));
    let mut manager = ConnectomeManager::new_for_testing_with_npu(npu);
    manager.setup_core_morphologies_for_testing();
    let mut ids = Vec::new();
    for (input, group, x) in [(true, 1u16, 0), (false, 2, 10), (true, 3, 20)] {
        let a = io_area(input, group, x);
        ids.push(a.cortical_id.as_base_64());
        manager.add_cortical_area(a).unwrap();
    }
    let custom = CorticalID::try_from_bytes(b"cplatecu").unwrap();
    manager
        .add_cortical_area(area(
            custom,
            "custom",
            40,
            CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
        ))
        .unwrap();
    let manager = Arc::new(RwLock::new(manager));
    let genome = Arc::new(RwLock::new(Some(
        feagi_evolutionary::create_genome_with_core_morphologies(
            "plates".to_string(),
            "Plates".to_string(),
        ),
    )));
    let ledger = Arc::new(
        ChangeLedger::new(
            ChangeLedgerConfig {
                session_capacity: 100,
                max_persisted_entries: 100,
                max_persisted_bytes: usize::MAX,
                agent_id_max_length: 64,
            },
            Arc::clone(&genome),
        )
        .unwrap(),
    );
    let inner = Arc::new(ConnectomeServiceImpl::new(
        Arc::clone(&manager),
        Arc::clone(&genome),
    ));
    let svc = RecordingConnectomeService::new(inner.clone(), Arc::clone(&ledger));
    Rig {
        manager,
        genome,
        ledger,
        inner,
        svc,
        ids,
        custom: custom.as_base_64(),
    }
}

fn uuid7() -> String {
    uuid::Uuid::now_v7().to_string()
}

#[tokio::test]
async fn io_plates_assign_reuse_distinct_and_other_owner_error() {
    let r = rig();
    let (a, b) = (uuid7(), uuid7());
    let pa = r
        .svc
        .assign_io_areas(&a, "agent a", vec![r.ids[0].clone()])
        .await
        .unwrap();
    let pa2 = r
        .svc
        .assign_io_areas(&a, "agent a", vec![r.ids[1].clone()])
        .await
        .unwrap();
    assert_eq!(pa, pa2, "second assign reuses the owner's plate");
    let pb = r
        .svc
        .assign_io_areas(&b, "agent b", vec![r.ids[2].clone()])
        .await
        .unwrap();
    assert_ne!(pa, pb);
    let plates = r.svc.list_io_plates().await.unwrap();
    assert_eq!(plates.len(), 2);
    let plate_a = plates.iter().find(|p| p.plate_id == pa).unwrap();
    let plate_b = plates.iter().find(|p| p.plate_id == pb).unwrap();
    assert_ne!(plate_a.anchor, plate_b.anchor);
    assert_eq!(plate_b.anchor[0], plate_a.anchor[0] + IO_PLATE_SLOT_SPACING);
    assert_eq!(plate_a.area_ids.len(), 2);

    let err = r
        .svc
        .assign_io_areas(&b, "agent b", vec![r.ids[0].clone()])
        .await
        .unwrap_err();
    match err {
        ServiceError::Conflict(msg) => assert!(msg.contains(&a), "names owner A: {msg}"),
        other => panic!("expected Conflict, got {other:?}"),
    }
    // A failed call changes nothing.
    assert_eq!(r.svc.list_io_plates().await.unwrap().len(), 2);
    assert_eq!(
        r.svc
            .get_io_plate_for_owner(&b)
            .await
            .unwrap()
            .unwrap()
            .area_ids,
        vec![r.ids[2].clone()]
    );
    assert_eq!(
        r.svc
            .get_io_plate_for_area(&r.ids[0])
            .await
            .unwrap()
            .unwrap()
            .plate_id,
        pa
    );
}

#[tokio::test]
async fn io_plates_non_io_area_is_rejected() {
    let r = rig();
    let err = r
        .svc
        .assign_io_areas(&uuid7(), "x", vec![r.custom.clone()])
        .await
        .unwrap_err();
    assert!(matches!(err, ServiceError::InvalidInput(_)), "{err:?}");
    assert!(r.svc.list_io_plates().await.unwrap().is_empty());
}

#[tokio::test]
async fn io_plates_unlock_keeps_areas_and_drops_their_mappings() {
    let r = rig();
    // One mapping on the first area.
    {
        let mut m = r.manager.write();
        let id = CorticalID::try_from_base_64(&r.ids[0]).unwrap();
        m.get_cortical_area_mut(&id).unwrap().properties.insert(
            "cortical_mapping_dst".to_string(),
            serde_json::json!({ r.custom.clone(): [{"morphology_id": "episodic_memory"}] }),
        );
    }
    let count = |r: &Rig| {
        let m = r.manager.read();
        let areas = m.get_cortical_area_ids().len();
        let maps: usize = m
            .get_cortical_area_ids()
            .iter()
            .filter_map(|id| m.get_cortical_area(id))
            .filter_map(|a| a.properties.get("cortical_mapping_dst"))
            .filter_map(|v| v.as_object().map(|o| o.len()))
            .sum();
        (areas, maps)
    };
    let owner = uuid7();
    let plate = r
        .svc
        .assign_io_areas(&owner, "a", r.ids[..2].to_vec())
        .await
        .unwrap();
    let before = count(&r);
    r.svc.unlock_io_plate(&plate).await.unwrap();
    // Areas stay; the mapping out of a plated area is deleted with the unlock.
    assert_eq!(count(&r), (4, 0), "areas unchanged, mapping gone");
    assert_eq!(before, (4, 1));
    assert!(r.svc.list_io_plates().await.unwrap().is_empty());
    let m = r.manager.read();
    for id in &r.ids {
        let a = m
            .get_cortical_area(&CorticalID::try_from_base_64(id).unwrap())
            .unwrap();
        assert!(raw_io_plate_id(a).is_none());
    }
    assert!(r.genome.read().as_ref().unwrap().io_plates.is_empty());
}

#[tokio::test]
async fn io_plates_missing_record_reads_unassigned() {
    let r = rig();
    {
        let mut m = r.manager.write();
        let id = CorticalID::try_from_base_64(&r.ids[0]).unwrap();
        m.get_cortical_area_mut(&id)
            .unwrap()
            .properties
            .insert("io_plate_id".to_string(), serde_json::json!("ghost-plate"));
    }
    assert!(r
        .svc
        .get_io_plate_for_area(&r.ids[0])
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn io_plates_round_trip_through_saved_genome() {
    let r = rig();
    r.svc
        .set_io_plate_reservation_scope(Some("S".to_string()))
        .await
        .unwrap();
    let owner = uuid7();
    let plate = r
        .svc
        .assign_io_areas(&owner, "agent a", r.ids[..2].to_vec())
        .await
        .unwrap();
    r.svc.move_io_plate(&plate, [7, 8, 9]).await.unwrap();
    r.svc
        .set_io_plate_index_map(
            &owner,
            std::collections::BTreeMap::from([("output/Servo/0".to_string(), 4u16)]),
        )
        .await
        .unwrap();
    let before = r.svc.get_io_plate_for_owner(&owner).await.unwrap().unwrap();
    assert_eq!(before.index_map["output/Servo/0"], 4);

    let json = {
        let mut g = r.genome.write();
        let genome = g.as_mut().unwrap();
        sync_runtime_genome_from_connectome(genome, &r.manager.read());
        feagi_evolutionary::save_genome_to_json(genome).unwrap()
    };
    let loaded = feagi_evolutionary::load_genome_from_json(&json).unwrap();
    assert_eq!(
        loaded.io_plates[&plate].index_map["output/Servo/0"], 4,
        "the index map is saved with the plate"
    );

    // Fresh runtime built only from the reloaded genome.
    let npu = Arc::new(TracingMutex::new(
        DynamicNPU::F32(RustNPU::new(StdRuntime, CPUBackend::new(), 10_000, 10_000, 10).unwrap()),
        "IoPlateReloadNPU",
    ));
    let mut fresh = ConnectomeManager::new_for_testing_with_npu(npu);
    fresh.setup_core_morphologies_for_testing();
    for a in loaded.cortical_areas.values() {
        if matches!(
            a.cortical_type,
            CorticalAreaType::BrainInput(_) | CorticalAreaType::BrainOutput(_)
        ) {
            fresh.add_cortical_area(a.clone()).unwrap();
        }
    }
    fresh.set_io_plate_scope(Some("S".to_string()));
    fresh.replace_io_plates(loaded.io_plates.clone());
    let fresh_svc =
        ConnectomeServiceImpl::new(Arc::new(RwLock::new(fresh)), Arc::new(RwLock::new(None)));
    let after = fresh_svc
        .get_io_plate_for_owner(&owner)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after, before);
    assert_eq!(after.anchor, [7, 8, 9]);
    assert_eq!(after.label, "agent a");
    assert_eq!(after.area_ids.len(), 2);
    drop(r.inner);
}

#[tokio::test]
async fn io_plates_every_mutation_records_a_non_replayable_entry() {
    let r = rig();
    let owner = uuid7();
    let plate = r
        .svc
        .assign_io_areas(&owner, "a", vec![r.ids[0].clone()])
        .await
        .unwrap();
    r.svc
        .assign_io_areas(&owner, "renamed", vec![])
        .await
        .unwrap();
    r.svc.set_io_plate_label(&plate, "again").await.unwrap();
    r.svc.move_io_plate(&plate, [1, 2, 3]).await.unwrap();
    r.svc.unlock_io_plate(&plate).await.unwrap();
    let page = r.ledger.changes_since(0, 100).unwrap();
    let kinds: Vec<&str> = page
        .changes
        .iter()
        .map(|c| match &c.operation {
            GenomeChangeOperation::CreateIoPlate { .. } => "create",
            GenomeChangeOperation::AssignIoAreas { .. } => "assign",
            GenomeChangeOperation::SetIoPlateLabel { .. } => "label",
            GenomeChangeOperation::MoveIoPlate { .. } => "move",
            GenomeChangeOperation::UnlockIoPlate { .. } => "unlock",
            _ => "other",
        })
        .collect();
    assert_eq!(
        kinds,
        vec!["create", "assign", "label", "assign", "label", "move", "unlock"]
    );
    assert!(page.changes.iter().all(|c| !c.replayable));
    // Never persisted into the genome's shipped history.
    assert!(r.genome.read().as_ref().unwrap().change_history.is_empty());
}

/// Save the rig's genome to JSON, then rebuild a fresh runtime from it under `scope`.
fn reload_under(r: &Rig, scope: Option<&str>) -> (ConnectomeManager, usize) {
    let json = {
        let mut g = r.genome.write();
        let genome = g.as_mut().unwrap();
        sync_runtime_genome_from_connectome(genome, &r.manager.read());
        feagi_evolutionary::save_genome_to_json(genome).unwrap()
    };
    let loaded = feagi_evolutionary::load_genome_from_json(&json).unwrap();
    let npu = Arc::new(TracingMutex::new(
        DynamicNPU::F32(RustNPU::new(StdRuntime, CPUBackend::new(), 10_000, 10_000, 10).unwrap()),
        "IoPlateScopeNPU",
    ));
    let mut fresh = ConnectomeManager::new_for_testing_with_npu(npu);
    fresh.setup_core_morphologies_for_testing();
    fresh.set_io_plate_scope(scope.map(str::to_string));
    let mut io_count = 0;
    for a in loaded.cortical_areas.values() {
        if matches!(
            a.cortical_type,
            CorticalAreaType::BrainInput(_) | CorticalAreaType::BrainOutput(_)
        ) {
            io_count += 1;
            fresh.add_cortical_area(a.clone()).unwrap();
        }
    }
    fresh.replace_io_plates(loaded.io_plates.clone());
    (fresh, io_count)
}

fn unassigned_io_areas(m: &ConnectomeManager) -> usize {
    m.get_cortical_area_ids()
        .into_iter()
        .filter_map(|id| m.get_cortical_area(id))
        .filter(|a| {
            matches!(
                a.cortical_type,
                CorticalAreaType::BrainInput(_) | CorticalAreaType::BrainOutput(_)
            ) && raw_io_plate_id(a).is_none()
        })
        .count()
}

#[tokio::test]
async fn io_plate_scope_same_scope_keeps_and_other_scope_drops() {
    let r = rig();
    r.svc
        .set_io_plate_reservation_scope(Some("S".to_string()))
        .await
        .unwrap();
    let owner = uuid7();
    r.svc
        .assign_io_areas(&owner, "a", r.ids[..2].to_vec())
        .await
        .unwrap();
    assert_eq!(
        r.svc
            .get_io_plate_for_owner(&owner)
            .await
            .unwrap()
            .unwrap()
            .reservation_scope,
        Some("S".to_string())
    );

    let (same, n) = reload_under(&r, Some("S"));
    assert_eq!(same.list_io_plates().len(), 1);
    assert_eq!(unassigned_io_areas(&same), n - 2);

    let (other, n) = reload_under(&r, Some("T"));
    assert!(other.list_io_plates().is_empty());
    assert_eq!(unassigned_io_areas(&other), n);
    assert_eq!(
        other.get_cortical_area_count(),
        same.get_cortical_area_count()
    );
}

#[tokio::test]
async fn io_plate_scope_missing_scope_fails_open() {
    // Plate made with no current scope: reload under S drops it.
    let r = rig();
    let owner = uuid7();
    r.svc
        .assign_io_areas(&owner, "a", r.ids[..2].to_vec())
        .await
        .unwrap();
    let (m, n) = reload_under(&r, Some("S"));
    assert!(m.list_io_plates().is_empty());
    assert_eq!(unassigned_io_areas(&m), n);
    // Plate made under S: reload with no current scope drops it.
    let r2 = rig();
    r2.svc
        .set_io_plate_reservation_scope(Some("S".to_string()))
        .await
        .unwrap();
    r2.svc
        .assign_io_areas(&owner, "a", r2.ids[..2].to_vec())
        .await
        .unwrap();
    let (m2, n2) = reload_under(&r2, None);
    assert!(m2.list_io_plates().is_empty());
    assert_eq!(unassigned_io_areas(&m2), n2);
}

#[tokio::test]
async fn io_plate_scope_runtime_setter_drops_and_does_not_resurrect() {
    let r = rig();
    r.svc
        .set_io_plate_reservation_scope(Some("S".to_string()))
        .await
        .unwrap();
    let owner = uuid7();
    let plate = r
        .svc
        .assign_io_areas(&owner, "a", r.ids[..2].to_vec())
        .await
        .unwrap();
    let before = r.ledger.changes_since(0, 100).unwrap().changes.len();
    // Same scope again drops nothing.
    assert!(r
        .svc
        .set_io_plate_reservation_scope(Some("S".to_string()))
        .await
        .unwrap()
        .is_empty());
    let dropped = r
        .svc
        .set_io_plate_reservation_scope(Some("T".to_string()))
        .await
        .unwrap();
    assert_eq!(dropped, vec![plate.clone()]);
    assert!(r.svc.list_io_plates().await.unwrap().is_empty());
    assert!(r
        .svc
        .get_io_plate_for_area(&r.ids[0])
        .await
        .unwrap()
        .is_none());
    // Runtime genome reflects it.
    {
        let g = r.genome.read();
        let g = g.as_ref().unwrap();
        assert!(g.io_plates.is_empty());
    }
    // Back to S: nothing returns.
    assert!(r
        .svc
        .set_io_plate_reservation_scope(Some("S".to_string()))
        .await
        .unwrap()
        .is_empty());
    assert!(r.svc.list_io_plates().await.unwrap().is_empty());
    assert_eq!(
        r.svc
            .get_io_plate_reservation_scope()
            .await
            .unwrap()
            .as_deref(),
        Some("S")
    );
    // The clear is one non-replayable entry.
    let page = r.ledger.changes_since(0, 100).unwrap();
    let added: Vec<_> = page.changes.iter().skip(before).collect();
    assert_eq!(added.len(), 1);
    assert!(matches!(
        added[0].operation,
        GenomeChangeOperation::UnlockIoPlate { .. }
    ));
    assert!(!added[0].replayable);
}

#[tokio::test]
async fn io_plate_scope_reassign_by_same_owner_updates_scope() {
    let r = rig();
    let owner = uuid7();
    r.svc
        .set_io_plate_reservation_scope(Some("S".to_string()))
        .await
        .unwrap();
    r.svc
        .assign_io_areas(&owner, "a", vec![r.ids[0].clone()])
        .await
        .unwrap();
    // New scope drops the plate; a new assign creates a fresh one stamped T.
    r.svc
        .set_io_plate_reservation_scope(Some("T".to_string()))
        .await
        .unwrap();
    r.svc
        .assign_io_areas(&owner, "a", vec![r.ids[0].clone()])
        .await
        .unwrap();
    let info = r.svc.get_io_plate_for_owner(&owner).await.unwrap().unwrap();
    assert_eq!(info.reservation_scope.as_deref(), Some("T"));
}

/// Wire `src -> dst` with one real synapse and a stored mapping rule.
fn wire_with_synapse(r: &Rig, src: &str, dst: &str) {
    let mut m = r.manager.write();
    let src = CorticalID::try_from_base_64(src).unwrap();
    let dst = CorticalID::try_from_base_64(dst).unwrap();
    let s = m
        .add_neuron(&src, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
        .unwrap();
    let t = m
        .add_neuron(&dst, 0, 0, 0, 1.0, 0.0, 0.1, 0.0, 0, 1, 1.0, 3, 1, false)
        .unwrap();
    m.create_synapse(s, t, 882_000.0, 200.0, 0).unwrap();
    m.update_cortical_mapping(
        &src,
        &dst,
        vec![serde_json::json!({"morphology_id": "all_to_all"})],
    )
    .unwrap();
}

fn synapse_count(r: &Rig) -> usize {
    let npu = r.manager.read().get_npu().unwrap().clone();
    let mut npu = npu.lock().unwrap();
    npu.rebuild_synapse_index();
    npu.get_synapse_count()
}

fn mapping_count(r: &Rig) -> usize {
    let m = r.manager.read();
    m.get_cortical_area_ids()
        .iter()
        .filter_map(|id| m.get_cortical_area(id))
        .filter_map(|a| a.properties.get("cortical_mapping_dst"))
        .filter_map(|v| v.as_object().map(|o| o.len()))
        .sum()
}

fn neuron_count(r: &Rig, id: &str) -> usize {
    r.manager
        .read()
        .get_neuron_count_in_area(&CorticalID::try_from_base_64(id).unwrap())
}

/// c, i: unlock unwires the plate's areas (mappings and synapses, both directions) and keeps
/// areas and neurons; a never-owned IO area keeps its wiring; the unwiring is not replayable.
#[tokio::test]
async fn io_plates_unlock_unwires_plated_areas_only_and_is_not_replayable() {
    let r = rig();
    // ids[0] (plated) <-> custom, ids[2] (never owned) -> custom.
    wire_with_synapse(&r, &r.ids[0].clone(), &r.custom.clone());
    wire_with_synapse(&r, &r.custom.clone(), &r.ids[0].clone());
    wire_with_synapse(&r, &r.ids[2].clone(), &r.custom.clone());
    r.manager
        .write()
        .get_npu()
        .unwrap()
        .lock()
        .unwrap()
        .rebuild_synapse_index();
    let neurons = neuron_count(&r, &r.ids[0]);
    assert_eq!(mapping_count(&r), 3);
    assert_eq!(synapse_count(&r), 3);
    let plate = r
        .svc
        .assign_io_areas(&uuid7(), "a", vec![r.ids[0].clone()])
        .await
        .unwrap();
    let before = r.ledger.changes_since(0, 100).unwrap().changes.len();
    r.svc.unlock_io_plate(&plate).await.unwrap();
    assert_eq!(
        mapping_count(&r),
        1,
        "only the never-owned area keeps its mapping"
    );
    assert_eq!(
        synapse_count(&r),
        1,
        "synapses of the unwired mappings are pruned"
    );
    assert_eq!(neuron_count(&r, &r.ids[0]), neurons, "neurons stay");
    assert!(r
        .manager
        .read()
        .get_cortical_area(&CorticalID::try_from_base_64(&r.ids[0]).unwrap())
        .is_some());
    // i: the unlock is one non-replayable entry; no replayable mapping change was recorded.
    let page = r.ledger.changes_since(0, 100).unwrap();
    let added: Vec<_> = page.changes.iter().skip(before).collect();
    assert_eq!(added.len(), 1);
    assert!(matches!(
        added[0].operation,
        GenomeChangeOperation::UnlockIoPlate { .. }
    ));
    assert!(page.changes.iter().all(|c| !c.replayable));
    assert!(!page.changes.iter().any(|c| matches!(
        c.operation,
        GenomeChangeOperation::UpdateCorticalMapping { .. }
    )));
}

/// A never-owned IO area (no io_plate_id, as in older genomes) with mappings joins an agent's
/// plate on assign and keeps its mappings and synapses; only Unlock removes them.
#[tokio::test]
async fn io_plates_assign_of_never_owned_wired_area_keeps_mappings() {
    let r = rig();
    wire_with_synapse(&r, &r.ids[0].clone(), &r.custom.clone());
    wire_with_synapse(&r, &r.custom.clone(), &r.ids[0].clone());
    assert_eq!(mapping_count(&r), 2);
    assert_eq!(synapse_count(&r), 2);
    {
        let m = r.manager.read();
        let a = m
            .get_cortical_area(&CorticalID::try_from_base_64(&r.ids[0]).unwrap())
            .unwrap();
        assert!(raw_io_plate_id(a).is_none(), "never owned");
    }
    let plate = r
        .svc
        .assign_io_areas(&uuid7(), "a", vec![r.ids[0].clone()])
        .await
        .unwrap();
    assert_eq!(
        r.svc
            .get_io_plate_for_area(&r.ids[0])
            .await
            .unwrap()
            .unwrap()
            .plate_id,
        plate,
        "area joined the agent's plate"
    );
    assert_eq!(mapping_count(&r), 2, "assign keeps mappings");
    assert_eq!(synapse_count(&r), 2, "assign keeps synapses");
    r.svc.unlock_io_plate(&plate).await.unwrap();
    assert_eq!(mapping_count(&r), 0, "unlock removes them");
}

/// h: a scope drop on the live setter and on load unwires the dropped plate's areas.
#[tokio::test]
async fn io_plate_scope_drop_unwires_on_setter_and_on_load() {
    let r = rig();
    r.svc
        .set_io_plate_reservation_scope(Some("S".to_string()))
        .await
        .unwrap();
    wire_with_synapse(&r, &r.ids[0].clone(), &r.custom.clone());
    wire_with_synapse(&r, &r.ids[2].clone(), &r.custom.clone());
    r.svc
        .assign_io_areas(&uuid7(), "a", vec![r.ids[0].clone()])
        .await
        .unwrap();
    // Load under another scope: only the plated area's mapping goes.
    let (fresh, _) = reload_under(&r, Some("T"));
    let wired = |m: &ConnectomeManager, id: &str| {
        m.get_cortical_area(&CorticalID::try_from_base_64(id).unwrap())
            .unwrap()
            .properties
            .get("cortical_mapping_dst")
            .and_then(|v| v.as_object())
            .is_some_and(|o| !o.is_empty())
    };
    assert!(!wired(&fresh, &r.ids[0]), "plated area unwired on load");
    assert!(
        wired(&fresh, &r.ids[2]),
        "never-owned area keeps its wiring"
    );
    // Live setter.
    r.svc
        .set_io_plate_reservation_scope(Some("T".to_string()))
        .await
        .unwrap();
    assert_eq!(mapping_count(&r), 1);
    assert_eq!(synapse_count(&r), 1);
    let page = r.ledger.changes_since(0, 100).unwrap();
    assert!(page.changes.iter().all(|c| !c.replayable));
}

/// Saving the index map is a non-replayable entry; a missing plate is NotFound.
#[tokio::test]
async fn io_plate_index_map_is_saved_non_replayable() {
    let r = rig();
    let owner = uuid7();
    let entries = std::collections::BTreeMap::from([("input/Vision/0".to_string(), 3u16)]);
    assert!(matches!(
        r.svc.set_io_plate_index_map(&owner, entries.clone()).await,
        Err(ServiceError::NotFound { .. })
    ));
    r.svc
        .assign_io_areas(&owner, "a", vec![r.ids[0].clone()])
        .await
        .unwrap();
    r.svc.set_io_plate_index_map(&owner, entries).await.unwrap();
    let plate = r.svc.get_io_plate_for_owner(&owner).await.unwrap().unwrap();
    assert_eq!(plate.index_map["input/Vision/0"], 3);
    let page = r.ledger.changes_since(0, 100).unwrap();
    assert!(page.changes.iter().any(|c| matches!(
        c.operation,
        GenomeChangeOperation::SetIoPlateIndexMap { .. }
    )));
    assert!(page.changes.iter().all(|c| !c.replayable));
    // Unlock drops the map with the plate.
    r.svc.unlock_io_plate(&plate.plate_id).await.unwrap();
    assert!(r
        .svc
        .get_io_plate_for_owner(&owner)
        .await
        .unwrap()
        .is_none());
}

/// Save after a scope-dropping load: the loaded RuntimeGenome still holds the dropped plate and
/// its wiring, but the save path syncs from the live connectome, so the saved JSON has no plate,
/// no `io_plate_id` on the formerly plated area and no mappings into or out of it, while a
/// never-owned IO area keeps its mappings.
#[tokio::test]
async fn io_plate_scope_drop_on_load_then_save_writes_unwired_genome() {
    let r = rig();
    r.svc
        .set_io_plate_reservation_scope(Some("S".to_string()))
        .await
        .unwrap();
    wire_with_synapse(&r, &r.ids[0].clone(), &r.custom.clone());
    wire_with_synapse(&r, &r.custom.clone(), &r.ids[0].clone());
    wire_with_synapse(&r, &r.ids[2].clone(), &r.custom.clone());
    let plate = r
        .svc
        .assign_io_areas(&uuid7(), "a", vec![r.ids[0].clone()])
        .await
        .unwrap();
    let json = {
        let mut g = r.genome.write();
        let genome = g.as_mut().unwrap();
        sync_runtime_genome_from_connectome(genome, &r.manager.read());
        feagi_evolutionary::save_genome_to_json(genome).unwrap()
    };
    assert!(json.contains(&plate), "saved under scope S keeps the plate");
    // Load under scope T, as the genome service does: the loaded genome is stored as is.
    let mut loaded = feagi_evolutionary::load_genome_from_json(&json).unwrap();
    let npu = Arc::new(TracingMutex::new(
        DynamicNPU::F32(RustNPU::new(StdRuntime, CPUBackend::new(), 10_000, 10_000, 10).unwrap()),
        "IoPlateSaveNPU",
    ));
    let mut fresh = ConnectomeManager::new_for_testing_with_npu(npu);
    fresh.setup_core_morphologies_for_testing();
    fresh.set_io_plate_scope(Some("T".to_string()));
    for a in loaded.cortical_areas.values() {
        fresh.add_cortical_area(a.clone()).unwrap();
    }
    let dropped = fresh.replace_io_plates(loaded.io_plates.clone());
    assert_eq!(dropped, vec![plate.clone()]);
    let _ = fresh.take_unwired_io_mappings();
    assert!(!loaded.io_plates.is_empty(), "loaded genome is stale");
    // The save path.
    sync_runtime_genome_from_connectome(&mut loaded, &fresh);
    let saved = feagi_evolutionary::save_genome_to_json(&loaded).unwrap();
    assert!(!saved.contains(&plate), "no plate in the saved JSON");
    let back = feagi_evolutionary::load_genome_from_json(&saved).unwrap();
    assert!(back.io_plates.is_empty());
    let plated = CorticalID::try_from_base_64(&r.ids[0]).unwrap();
    let never = CorticalID::try_from_base_64(&r.ids[2]).unwrap();
    let custom = CorticalID::try_from_base_64(&r.custom).unwrap();
    assert!(raw_io_plate_id(&back.cortical_areas[&plated]).is_none());
    let dst_len = |id: &CorticalID| {
        back.cortical_areas[id]
            .properties
            .get("cortical_mapping_dst")
            .and_then(|v| v.as_object())
            .map_or(0, |o| o.len())
    };
    assert_eq!(dst_len(&plated), 0, "no mapping out of the plated area");
    assert_eq!(dst_len(&never), 1, "never-owned area keeps its mapping");
    let custom_dst = back.cortical_areas[&custom]
        .properties
        .get("cortical_mapping_dst")
        .and_then(|v| v.as_object())
        .cloned()
        .unwrap_or_default();
    assert!(
        !custom_dst.contains_key(&plated.as_base_64()),
        "no mapping into the plated area"
    );
}
