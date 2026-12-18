// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

//! HTTP-level tests for the region board model: exported ports in region reads, and the move
//! endpoints (`change_cortical_area_region`, `change_region_parent`, `relocate_members` with
//! `parent_region_id`). Requests go through the real router over real services. Fixtures are
//! neutral.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use feagi_api::transports::http::server::{create_http_server, ApiState};
use feagi_brain_development::ConnectomeManager;
use feagi_npu_burst_engine::backend::CPUBackend;
use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
use feagi_npu_runtime::StdRuntime;
use feagi_services::impls::{
    AnalyticsServiceImpl, ConnectomeServiceImpl, GenomeServiceImpl, NeuronServiceImpl,
    SystemServiceImpl,
};
use feagi_services::{ConnectomeService, GenomeService};
use feagi_structures::genomic::brain_regions::{BrainRegion, RegionID, RegionType};
use feagi_structures::genomic::cortical_area::{
    CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
};
use parking_lot::RwLock;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use tower::ServiceExt;

/// Runtime service that is never exercised by augment.
struct UnusedRuntimeService;

fn unused<T>() -> feagi_services::ServiceResult<T> {
    Err(feagi_services::ServiceError::NotImplemented(
        "UnusedRuntimeService".to_string(),
    ))
}

#[async_trait::async_trait]
impl feagi_services::RuntimeService for UnusedRuntimeService {
    async fn start(&self) -> feagi_services::ServiceResult<()> {
        unused()
    }
    async fn stop(&self) -> feagi_services::ServiceResult<()> {
        unused()
    }
    async fn pause(&self) -> feagi_services::ServiceResult<()> {
        unused()
    }
    async fn resume(&self) -> feagi_services::ServiceResult<()> {
        unused()
    }
    async fn step(&self, _n: u32) -> feagi_services::ServiceResult<u64> {
        unused()
    }
    async fn get_status(&self) -> feagi_services::ServiceResult<feagi_services::RuntimeStatus> {
        unused()
    }
    async fn set_frequency(&self, _frequency_hz: f64) -> feagi_services::ServiceResult<()> {
        unused()
    }
    async fn get_burst_count(&self) -> feagi_services::ServiceResult<u64> {
        unused()
    }
    async fn reset_burst_count(&self) -> feagi_services::ServiceResult<()> {
        unused()
    }
    async fn get_fcl_snapshot(&self) -> feagi_services::ServiceResult<Vec<(u64, f32)>> {
        unused()
    }
    async fn get_fcl_snapshot_with_cortical_idx(
        &self,
    ) -> feagi_services::ServiceResult<Vec<(u64, u32, f32)>> {
        unused()
    }
    async fn get_fire_queue_sample(
        &self,
    ) -> feagi_services::ServiceResult<
        HashMap<u32, (Vec<u32>, Vec<u32>, Vec<u32>, Vec<u32>, Vec<f32>)>,
    > {
        unused()
    }
    async fn get_fire_ledger_configs(&self) -> feagi_services::ServiceResult<Vec<(u32, usize)>> {
        unused()
    }
    async fn configure_fire_ledger_window(
        &self,
        _cortical_idx: u32,
        _window_size: usize,
    ) -> feagi_services::ServiceResult<()> {
        unused()
    }
    async fn get_fcl_sampler_config(&self) -> feagi_services::ServiceResult<(f64, u32)> {
        unused()
    }
    async fn set_fcl_sampler_config(
        &self,
        _sample_rate: Option<f64>,
        _max_samples: Option<u32>,
    ) -> feagi_services::ServiceResult<()> {
        unused()
    }
    async fn get_area_fcl_sample_rate(&self, _area_id: u32) -> feagi_services::ServiceResult<f64> {
        unused()
    }
    async fn set_area_fcl_sample_rate(
        &self,
        _area_id: u32,
        _sample_rate: f64,
    ) -> feagi_services::ServiceResult<()> {
        unused()
    }
    async fn inject_sensory_by_coordinates(
        &self,
        _cortical_area_name: &str,
        _coordinates: &[(u32, u32, u32, f32)],
        _mode: feagi_services::traits::runtime_service::ManualStimulationMode,
    ) -> feagi_services::ServiceResult<usize> {
        unused()
    }
    async fn register_motor_subscriptions(
        &self,
        _agent_id: &str,
        _cortical_ids: Vec<String>,
        _rate_hz: f64,
    ) -> feagi_services::ServiceResult<()> {
        unused()
    }
    async fn register_visualization_subscriptions(
        &self,
        _agent_id: &str,
        _rate_hz: f64,
    ) -> feagi_services::ServiceResult<()> {
        unused()
    }
    fn unregister_motor_subscriptions(&self, _agent_id: &str) {}
    fn unregister_visualization_subscriptions(&self, _agent_id: &str) {}
    async fn reset_cortical_area_states(
        &self,
        _cortical_indices: &[u32],
    ) -> feagi_services::ServiceResult<Vec<(u32, usize)>> {
        unused()
    }
    fn clear_all_motor_subscriptions(&self) {}
    fn clear_all_visualization_subscriptions(&self) {}
}

fn area(id: CorticalID, name: &str) -> CorticalArea {
    CorticalArea::new(
        id,
        0,
        name.to_string(),
        CorticalAreaDimensions::new(1, 1, 1).unwrap(),
        (0, 0, 0).into(),
        CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire),
    )
    .unwrap()
}

struct Brain {
    state: ApiState,
    outer: String,
    inner: String,
    sibling: String,
    a: CorticalID,
    c: CorticalID,
    exp: CorticalID,
    b: CorticalID,
}

/// Root holds `Outer` (areas a, c; child `Inner` with area exp) and `Sibling` (area b).
fn build_brain() -> Brain {
    let npu = Arc::new(TracingMutex::new(
        DynamicNPU::F32(
            RustNPU::new(StdRuntime, CPUBackend::new(), 10_000, 10_000, 10).expect("npu"),
        ),
        "region-board-http-test-npu",
    ));
    let mut connectome = ConnectomeManager::new_for_testing_with_npu(Arc::clone(&npu));
    connectome.setup_core_morphologies_for_testing();
    let a = CorticalID::try_from_bytes(b"cbrd_a01").unwrap();
    let c = CorticalID::try_from_bytes(b"cbrd_c01").unwrap();
    let exp = CorticalID::try_from_bytes(b"cbrd_e01").unwrap();
    let b = CorticalID::try_from_bytes(b"cbrd_b01").unwrap();
    for (id, name) in [(a, "a"), (c, "c"), (exp, "exp"), (b, "b")] {
        connectome.add_cortical_area(area(id, name)).unwrap();
    }
    let root_id = RegionID::new();
    let outer_id = RegionID::new();
    let inner_id = RegionID::new();
    let sibling_id = RegionID::new();
    let mk = |id: RegionID, name: &str, areas: &[CorticalID]| {
        BrainRegion::new(id, name.to_string(), RegionType::Undefined)
            .unwrap()
            .with_areas(areas.iter().copied())
    };
    connectome
        .add_brain_region(mk(root_id, "Root", &[]), None)
        .unwrap();
    connectome
        .add_brain_region(mk(outer_id, "Outer", &[a, c]), Some(root_id.to_string()))
        .unwrap();
    connectome
        .add_brain_region(mk(inner_id, "Inner", &[exp]), Some(outer_id.to_string()))
        .unwrap();
    connectome
        .add_brain_region(mk(sibling_id, "Sibling", &[b]), Some(root_id.to_string()))
        .unwrap();

    let mut genome = feagi_evolutionary::templates::create_genome_with_core_areas(
        "g".to_string(),
        "g".to_string(),
    );
    for id in [a, c, exp, b] {
        genome
            .cortical_areas
            .insert(id, connectome.get_cortical_area(&id).unwrap().clone());
    }
    for region_id in connectome.get_brain_region_ids() {
        genome.brain_regions.insert(
            region_id.to_string(),
            connectome.get_brain_region(region_id).unwrap().clone(),
        );
    }

    let manager = Arc::new(RwLock::new(connectome));
    let genome_service_impl = Arc::new(GenomeServiceImpl::new(Arc::clone(&manager)));
    let current_genome = genome_service_impl.get_current_genome_arc();
    let genome_load_counter = genome_service_impl.get_genome_load_counter_arc();
    let genome_load_timestamp = genome_service_impl.get_genome_load_timestamp_arc();
    *current_genome.write() = Some(genome);
    let mut connectome_impl = ConnectomeServiceImpl::new(Arc::clone(&manager), current_genome);
    connectome_impl.set_genome_load_signals(genome_load_counter, genome_load_timestamp);
    let connectome_service: Arc<dyn ConnectomeService + Send + Sync> = Arc::new(connectome_impl);
    let genome_service: Arc<dyn GenomeService + Send + Sync> = genome_service_impl;
    let (genome_transition_lock, genome_transition_in_progress) =
        ApiState::init_genome_transition_controls();
    let state = ApiState {
        network_connection_info_provider: None,
        agent_service: None,
        analytics_service: Arc::new(AnalyticsServiceImpl::new(Arc::clone(&manager), None)),
        connectome_service,
        genome_service,
        neuron_service: Arc::new(NeuronServiceImpl::new(Arc::clone(&manager))),
        runtime_service: Arc::new(UnusedRuntimeService),
        system_service: Arc::new(SystemServiceImpl::new(
            Arc::clone(&manager),
            None,
            feagi_services::types::VersionInfo::default(),
        )),
        feagi_session_timestamp: 0,
        filesystem_data_root: ApiState::filesystem_data_root_from_config(std::path::Path::new("")),
        memory_stats_cache: None,
        amalgamation_state: ApiState::init_amalgamation_state(),
        genome_transition_lock,
        genome_transition_in_progress,
        genome_transition_holder: ApiState::init_genome_transition_holder(),
        last_failed_mutation: ApiState::init_last_failed_mutation(),
        change_ledger: None,
        agent_handler: None,
    };
    Brain {
        state,
        outer: outer_id.to_string(),
        inner: inner_id.to_string(),
        sibling: sibling_id.to_string(),
        a,
        c,
        exp,
        b,
    }
}

async fn call(state: &ApiState, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::builder()
        .uri(path)
        .method(method)
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(&body).unwrap()))
        .unwrap();
    let response = create_http_server(state.clone())
        .oneshot(request)
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

impl Brain {
    async fn members(&self) -> Value {
        let (status, body) = call(
            &self.state,
            "GET",
            "/v1/region/regions_members",
            Value::Null,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }

    async fn put_region(&self, region: &str, mut body: Value) -> (StatusCode, Value) {
        body["region_id"] = json!(region);
        call(&self.state, "PUT", "/v1/region/region", body).await
    }
}

#[tokio::test]
async fn regions_members_returns_exported_ports_and_reads_port_encoding_through() {
    let brain = build_brain();
    let exp = brain.exp.as_base_64();
    let entry = json!({ "kind": "Boolean", "signed": false, "frame": null, "positioning": null });
    let (status, body) = brain
        .put_region(
            &brain.inner,
            json!({ "designated_outputs": [exp.clone()], "port_encoding": { exp.clone(): entry } }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Outer exports the child's port: a non-member entry owned by a direct child.
    let (status, body) = brain
        .put_region(&brain.outer, json!({ "designated_outputs": [exp.clone()] }))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let members = brain.members().await;
    assert_eq!(
        members[&brain.outer]["designated_outputs"],
        json!([exp.clone()])
    );
    assert_eq!(
        members[&brain.inner]["designated_outputs"],
        json!([exp.clone()])
    );
    let outer_entry = &members[&brain.outer]["port_encoding"][&exp];
    assert_eq!(outer_entry["kind"], json!("Boolean"), "{members}");
    assert_eq!(outer_entry["source"], json!("author"));

    // An id no direct child has as a port is refused.
    let (status, _) = brain
        .put_region(&brain.sibling, json!({ "designated_outputs": [exp] }))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn change_cortical_area_region_moves_and_refuses_added_violations() {
    let brain = build_brain();
    let rule = json!({"morphology_id": "projector", "postSynapticCurrent_multiplier": 1.0, "synapse_attractivity": 100});
    brain
        .state
        .connectome_service
        .update_cortical_mapping(brain.a.as_base_64(), brain.c.as_base_64(), vec![rule])
        .await
        .expect("a -> c stays inside Outer");

    // a would leave Outer while c (not moved) cannot become an input of Outer: refused, 409.
    let (status, body) = call(
        &brain.state,
        "PUT",
        "/v1/region/change_cortical_area_region",
        json!({ "cortical_area_id": brain.a.as_base_64(), "region_id": brain.sibling }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let members = brain.members().await;
    assert!(members[&brain.outer]["areas"]
        .as_array()
        .unwrap()
        .contains(&json!(brain.a.as_base_64())));

    // An area with no mappings moves freely.
    let (status, body) = call(
        &brain.state,
        "PUT",
        "/v1/region/change_cortical_area_region",
        json!({ "cortical_area_id": brain.b.as_base_64(), "region_id": brain.outer }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["notices"].as_array().unwrap().is_empty(), "{body}");
    let members = brain.members().await;
    assert!(members[&brain.outer]["areas"]
        .as_array()
        .unwrap()
        .contains(&json!(brain.b.as_base_64())));
}

#[tokio::test]
async fn relocate_members_with_parent_region_id_moves_regions_and_areas() {
    let brain = build_brain();
    let (status, body) = call(
        &brain.state,
        "PUT",
        "/v1/region/relocate_members",
        json!({
            brain.inner.clone(): { "parent_region_id": brain.sibling, "coordinate_2d": [1, 2] },
            brain.c.as_base_64(): { "parent_region_id": brain.sibling, "coordinate_2d": [3, 4] }
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body["notices"].is_array() && body["violations"].is_array(),
        "{body}"
    );
    let members = brain.members().await;
    assert_eq!(
        members[&brain.inner]["parent_region_id"],
        json!(brain.sibling)
    );
    assert!(members[&brain.sibling]["areas"]
        .as_array()
        .unwrap()
        .contains(&json!(brain.c.as_base_64())));

    // Moving a region under its own descendant is refused.
    let (status, _) = call(
        &brain.state,
        "PUT",
        "/v1/region/change_region_parent",
        json!({ "region_id": brain.sibling, "parent_region_id": brain.inner }),
    )
    .await;
    assert_ne!(status, StatusCode::OK);
}

#[tokio::test]
async fn wiring_designates_only_the_ports_a_crossing_needs() {
    let brain = build_brain();
    let svc = brain.state.connectome_service.as_ref();
    let (a, c, exp, b) = (
        brain.a.as_base_64(),
        brain.c.as_base_64(),
        brain.exp.as_base_64(),
        brain.b.as_base_64(),
    );
    // Same region: nothing becomes a port.
    assert!(svc
        .designate_ports_for_mapping(&a, &c)
        .await
        .unwrap()
        .is_empty());
    let members = brain.members().await;
    assert_eq!(members[&brain.outer]["designated_inputs"], json!([]));
    assert_eq!(members[&brain.outer]["designated_outputs"], json!([]));

    // Destination in a child region: only the child's edge is crossed.
    let notices = svc.designate_ports_for_mapping(&a, &exp).await.unwrap();
    assert_eq!(notices.len(), 1, "{notices:?}");
    let members = brain.members().await;
    assert_eq!(members[&brain.inner]["designated_inputs"], json!([exp]));
    assert_eq!(members[&brain.outer]["designated_outputs"], json!([]));

    // Sibling regions: source is an output of Outer, destination an input of Sibling.
    let notices = svc.designate_ports_for_mapping(&a, &b).await.unwrap();
    assert_eq!(notices.len(), 2, "{notices:?}");
    let members = brain.members().await;
    assert_eq!(members[&brain.outer]["designated_outputs"], json!([a]));
    assert_eq!(members[&brain.sibling]["designated_inputs"], json!([b]));
}

/// POST with a literally empty body (no JSON at all).
async fn post_empty_body(state: &ApiState, path: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .uri(path)
        .method("POST")
        .header("content-type", "application/json")
        .body(Body::empty())
        .unwrap();
    let response = create_http_server(state.clone())
        .oneshot(request)
        .await
        .unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn validate_runs_the_live_genome_and_reports_boundary_crossings_as_warnings() {
    let brain = build_brain();

    // Empty body and `{}` both validate the live genome; no crossing yet.
    let (status, empty) = post_empty_body(&brain.state, "/v1/genome/validate").await;
    assert_eq!(status, StatusCode::OK, "{empty}");
    let (status, braces) = call(&brain.state, "POST", "/v1/genome/validate", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{braces}");
    assert_eq!(empty["valid"], braces["valid"]);
    assert_eq!(empty["valid"], json!(true), "{empty}");
    assert_eq!(
        empty["warnings_total"],
        json!(empty["warnings"].as_array().unwrap().len())
    );
    let baseline = empty["warnings_total"].as_u64().unwrap();

    // Write a mapping that crosses region edges outside any port (import path skips the rule).
    brain
        .state
        .connectome_service
        .update_cortical_mapping_for_import(
            brain.a.as_base_64(),
            brain.b.as_base_64(),
            vec![json!({
                "morphology_id": "projector",
                "morphology_scalar": [1, 1, 1],
                "postSynapticCurrent_multiplier": 1.0,
                "plasticity_flag": false
            })],
        )
        .await
        .unwrap();
    let (status, after) = post_empty_body(&brain.state, "/v1/genome/validate").await;
    assert_eq!(status, StatusCode::OK, "{after}");
    assert_eq!(
        after["valid"],
        json!(true),
        "a crossing is a warning, never an error: {after}"
    );
    assert!(
        after["warnings_total"].as_u64().unwrap() > baseline,
        "{after}"
    );
}
