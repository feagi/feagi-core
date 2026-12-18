// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

//! Reads of the connectome wait a bounded time for a brief writer instead of failing.

use feagi_brain_development::ConnectomeManager;
use feagi_npu_burst_engine::backend::CPUBackend;
use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
use feagi_npu_runtime::StdRuntime;
use feagi_services::{ConnectomeService, ConnectomeServiceImpl};
use parking_lot::RwLock;
use std::sync::Arc;
use std::time::Duration;

fn service() -> (ConnectomeServiceImpl, Arc<RwLock<ConnectomeManager>>) {
    let npu = RustNPU::new(StdRuntime, CPUBackend::new(), 100_000, 1_000_000, 10).expect("npu");
    let npu = Arc::new(TracingMutex::new(DynamicNPU::F32(npu), "read-contention"));
    let manager = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
        npu,
    )));
    let svc = ConnectomeServiceImpl::new(Arc::clone(&manager), Arc::new(RwLock::new(None)));
    (svc, manager)
}

#[tokio::test]
async fn id_name_map_waits_for_a_brief_writer() {
    let (svc, manager) = service();
    let writer_manager = Arc::clone(&manager);
    let (locked_tx, locked_rx) = std::sync::mpsc::channel();
    let writer = std::thread::spawn(move || {
        let _guard = writer_manager.write();
        locked_tx.send(()).expect("signal");
        std::thread::sleep(Duration::from_millis(300));
    });
    locked_rx.recv().expect("writer holds the lock");

    let map = svc
        .get_cortical_id_name_map()
        .await
        .expect("map after wait");
    let ids = svc.get_cortical_area_ids().await.expect("ids after wait");
    assert_eq!(map.len(), ids.len());
    writer.join().expect("writer thread");
}

#[tokio::test]
async fn id_read_times_out_as_unavailable_when_writer_stays() {
    let (svc, manager) = service();
    let writer_manager = Arc::clone(&manager);
    let (locked_tx, locked_rx) = std::sync::mpsc::channel();
    let writer = std::thread::spawn(move || {
        let _guard = writer_manager.write();
        locked_tx.send(()).expect("signal");
        std::thread::sleep(Duration::from_millis(3_000));
    });
    locked_rx.recv().expect("writer holds the lock");
    let err = svc
        .get_cortical_area_ids()
        .await
        .expect_err("a held write lock must time out");
    assert!(matches!(
        err,
        feagi_services::types::ServiceError::Unavailable(_)
    ));
    writer.join().expect("writer thread");
}
