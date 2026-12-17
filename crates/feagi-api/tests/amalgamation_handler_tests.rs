// Copyright 2025 Neuraville Inc.
// SPDX-License-Identifier: Apache-2.0

//! Handler-level tests for `POST /v1/genome/amalgamation_destination` (augment).
//!
//! The harness builds an `ApiState` over the real `ConnectomeServiceImpl` and
//! `GenomeServiceImpl` (they share one `RuntimeGenome`), gives it a host brain (root region,
//! one host region, two host areas, one host modulator), queues a guest genome as the pending
//! amalgamation and calls the handler directly. Fixtures are neutral and generic.

use feagi_api::amalgamation::{
    AmalgamationPending, AmalgamationPendingSummary, AmalgamationSource,
};
use feagi_api::common::{ApiError, Json, Query, State};
use feagi_api::endpoints::block_wiring::{post_block_wiring, post_block_wiring_removal};
use feagi_api::endpoints::genome::{
    post_amalgamation_by_payload_with_fit, post_amalgamation_destination,
};
use feagi_api::transports::http::server::ApiState;
use feagi_brain_development::ConnectomeManager;
use feagi_evolutionary::templates::create_genome_with_core_areas;
use feagi_evolutionary::{
    GenomeMetadata, GenomeSignatures, GenomeStats, ModulatorInstance, ModulatorRegistry,
    ModulatorWrite, Morphology, MorphologyParameters, MorphologyRegistry, MorphologyType,
    PhysiologyConfig, PlanMorphology, RuntimeGenome,
};
use feagi_npu_burst_engine::backend::CPUBackend;
use feagi_npu_burst_engine::{DynamicNPU, RustNPU, TracingMutex};
use feagi_npu_runtime::StdRuntime;
use feagi_services::impls::{
    AnalyticsServiceImpl, ConnectomeServiceImpl, GenomeServiceImpl, NeuronServiceImpl,
    SystemServiceImpl,
};
use feagi_services::types::{CreateBrainRegionParams, CreateCorticalAreaParams};
use feagi_services::{ConnectomeService, GenomeService};
use feagi_structures::genomic::brain_regions::{
    BrainRegion, RegionID, RegionType, ROOT_BRAIN_REGION_NAME,
};
use feagi_structures::genomic::classifiers::{Classifier, ClassifierClassBinding};
use feagi_structures::genomic::cortical_area::{
    CorticalArea, CorticalAreaDimensions, CorticalAreaType, CorticalID, CustomCorticalType,
    MemoryCorticalType,
};
use feagi_structures::genomic::descriptors::GenomeCoordinate3D;
use feagi_structures::genomic::ModulatorKind;
use parking_lot::RwLock;
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

type HandlerResponse = HashMap<String, Value>;

// ---------------------------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------------------------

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

const GUEST_TITLE: &str = "Guest Block";

/// A host brain behind a real `ApiState`.
struct TestBrain {
    state: ApiState,
    root_id: String,
    host_area_ids: Vec<String>,
}

/// Which host ids a guest may collide with.
fn host_area_id(tag: u8) -> CorticalID {
    cortical_id(b'c', tag)
}

fn cortical_id(prefix: u8, tag: u8) -> CorticalID {
    let mut bytes = *b"c_______";
    bytes[0] = prefix;
    bytes[1] = tag;
    CorticalID::try_from_bytes(&bytes).expect("cortical id")
}

fn reward_write() -> ModulatorWrite {
    modulator_write(ModulatorKind::Reward)
}

fn modulator_write(kind: ModulatorKind) -> ModulatorWrite {
    ModulatorWrite {
        kind: kind.as_str().to_string(),
        magnitude_percent: 100.0,
        effect_duration_bursts: 1,
        rest_bursts: 0,
        graded: false,
        full_scale_potential: None,
        driver_cortical_id: None,
        recency_window_bursts: None,
    }
}

fn new_region_id() -> String {
    RegionID::new().to_string()
}

fn host_area_params(id: &CorticalID, name: &str, region_id: &str) -> CreateCorticalAreaParams {
    CreateCorticalAreaParams {
        cortical_id: id.as_base_64(),
        name: name.to_string(),
        dimensions: (1, 1, 1),
        position: (0, 0, 0),
        area_type: "Custom".to_string(),
        visible: Some(true),
        sub_group: None,
        neurons_per_voxel: Some(1),
        postsynaptic_current: None,
        plasticity_constant: None,
        degeneration: None,
        psp_uniform_distribution: None,
        firing_threshold_increment: None,
        firing_threshold_limit: None,
        consecutive_fire_count: None,
        snooze_period: None,
        refractory_period: None,
        leak_coefficient: None,
        leak_variability: None,
        neuron_constant_leak: None,
        burst_engine_active: None,
        properties: Some(HashMap::from([(
            "parent_region_id".to_string(),
            json!(region_id),
        )])),
    }
}

/// Build a host brain: root region, one host region under it, two host areas in that region
/// (ids `host_area_id(b'h')` and `host_area_id(b'i')`) and one host modulator `shared`
/// (reward). `neuron_capacity` sizes the NPU.
async fn build_host(neuron_capacity: usize) -> TestBrain {
    let npu = RustNPU::new(
        StdRuntime,
        CPUBackend::new(),
        neuron_capacity,
        10_000_000,
        10,
    )
    .expect("npu");
    let npu = Arc::new(TracingMutex::new(
        DynamicNPU::F32(npu),
        "amalgamation-handler-test-npu",
    ));
    let manager = Arc::new(RwLock::new(ConnectomeManager::new_for_testing_with_npu(
        Arc::clone(&npu),
    )));
    let genome_service_impl = Arc::new(GenomeServiceImpl::new(Arc::clone(&manager)));
    let current_genome = genome_service_impl.get_current_genome_arc();
    let genome_load_counter = genome_service_impl.get_genome_load_counter_arc();
    let genome_load_timestamp = genome_service_impl.get_genome_load_timestamp_arc();
    *current_genome.write() = Some(create_genome_with_core_areas(
        "host".to_string(),
        "host".to_string(),
    ));
    let mut connectome_impl = ConnectomeServiceImpl::new(Arc::clone(&manager), current_genome);
    connectome_impl.set_genome_load_signals(genome_load_counter, genome_load_timestamp);
    let connectome_service: Arc<dyn ConnectomeService + Send + Sync> = Arc::new(connectome_impl);
    let genome_service: Arc<dyn GenomeService + Send + Sync> = genome_service_impl;

    let root_id = new_region_id();
    let host_region_id = new_region_id();
    for (id, name, parent) in [
        (&root_id, "root", None),
        (&host_region_id, "host_circuit", Some(root_id.clone())),
    ] {
        connectome_service
            .create_brain_region(CreateBrainRegionParams {
                region_id: id.clone(),
                name: name.to_string(),
                region_type: "Custom".to_string(),
                parent_id: parent,
                properties: None,
            })
            .await
            .expect("host region");
    }
    let host_ids = [host_area_id(b'h'), host_area_id(b'i')];
    genome_service
        .create_cortical_areas(vec![
            host_area_params(&host_ids[0], "host_a", &host_region_id),
            host_area_params(&host_ids[1], "host_b", &host_region_id),
        ])
        .await
        .expect("host areas");
    genome_service
        .create_modulator("shared".to_string(), reward_write())
        .await
        .expect("host modulator");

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
    TestBrain {
        state,
        root_id,
        host_area_ids: host_ids.iter().map(CorticalID::as_base_64).collect(),
    }
}

impl TestBrain {
    /// Queue `guest` as the pending amalgamation; returns the amalgamation id.
    fn queue(&self, guest: &RuntimeGenome, source: AmalgamationSource) -> String {
        let amalgamation_id = new_region_id();
        let genome_json = feagi_evolutionary::save_genome_to_json(guest).expect("guest json");
        self.state.amalgamation_state.write().pending = Some(AmalgamationPending {
            summary: AmalgamationPendingSummary {
                amalgamation_id: amalgamation_id.clone(),
                genome_title: GUEST_TITLE.to_string(),
                circuit_size: [1, 1, 1],
            },
            source,
            genome_json,
            fit_plan: None,
            fit_host_ends: HashMap::new(),
            source_release_id: None,
            source_catalog: None,
        });
        amalgamation_id
    }

    /// Queue `guest` with a fit plan through the real queue endpoint (validation, plan storage and
    /// circuit sizing all run there). Returns the amalgamation id.
    async fn queue_with_plan(
        &self,
        guest: &RuntimeGenome,
        plan: Value,
    ) -> Result<String, ApiError> {
        let genome: Value = serde_json::from_str(
            &feagi_evolutionary::save_genome_to_json(guest).expect("guest json"),
        )
        .expect("guest value");
        post_amalgamation_by_payload_with_fit(
            State(self.state.clone()),
            Json(json!({ "genome": genome, "fit_plan": plan, "source_release_id": "release-1", "source_catalog": "staging" })),
        )
        .await
        .map(|json| json.0["amalgamation_id"].clone())
    }

    fn pending_count(&self) -> usize {
        usize::from(self.state.amalgamation_state.read().pending.is_some())
    }

    fn pending_circuit_size(&self) -> [i32; 3] {
        self.state
            .amalgamation_state
            .read()
            .pending
            .as_ref()
            .expect("pending")
            .summary
            .circuit_size
    }

    /// Queue `guest` and confirm it under the root region at the origin.
    async fn augment(
        &self,
        guest: &RuntimeGenome,
        source: AmalgamationSource,
    ) -> (String, Result<HandlerResponse, ApiError>) {
        self.augment_with_plan(guest, source, None).await
    }

    /// As `augment`, with an optional fit plan carried on the queue call. A plan that the queue
    /// endpoint refuses comes back as the error (nothing pending). The confirmation body is
    /// always the unchanged Brain Visualizer shape.
    async fn augment_with_plan(
        &self,
        guest: &RuntimeGenome,
        source: AmalgamationSource,
        fit_plan: Option<Value>,
    ) -> (String, Result<HandlerResponse, ApiError>) {
        let id = match fit_plan {
            Some(plan) => match self.queue_with_plan(guest, plan).await {
                Ok(id) => id,
                Err(error) => return (String::new(), Err(error)),
            },
            None => self.queue(guest, source),
        };
        let result = self.confirm(&id).await;
        (id, result)
    }

    /// Confirm the pending amalgamation `id` under the root region at the origin.
    async fn confirm(&self, id: &str) -> Result<HandlerResponse, ApiError> {
        let params = HashMap::from([
            ("amalgamation_id".to_string(), id.to_string()),
            ("circuit_origin_x".to_string(), "0".to_string()),
            ("circuit_origin_y".to_string(), "0".to_string()),
            ("circuit_origin_z".to_string(), "0".to_string()),
        ]);
        let body = HashMap::from([("brain_region_id".to_string(), json!(self.root_id))]);
        post_amalgamation_destination(State(self.state.clone()), Query(params), Json(body))
            .await
            .map(|json| json.0)
    }

    fn pending_cleared(&self) -> bool {
        self.state.amalgamation_state.read().pending.is_none()
    }

    fn last_history_status(&self) -> Option<String> {
        self.state
            .amalgamation_state
            .read()
            .history
            .last()
            .map(|entry| entry.status.clone())
    }

    async fn snapshot(&self) -> HostSnapshot {
        let connectome = &self.state.connectome_service;
        let regions = connectome.list_brain_regions().await.expect("regions");
        let live_areas: BTreeSet<String> = connectome
            .get_cortical_area_ids()
            .await
            .expect("areas")
            .into_iter()
            .collect();
        HostSnapshot {
            areas: live_areas.clone(),
            regions: regions.iter().map(|r| r.region_id.clone()).collect(),
            region_members: regions
                .iter()
                .map(|r| {
                    let mut areas = r.cortical_areas.clone();
                    areas.sort();
                    (r.region_id.clone(), areas)
                })
                .collect(),
            modulators: self
                .state
                .genome_service
                .list_modulators()
                .await
                .expect("modulators")
                .as_object()
                .map(|o| o.keys().cloned().collect())
                .unwrap_or_default(),
            morphologies: connectome
                .get_morphologies()
                .await
                .expect("morphologies")
                .keys()
                .cloned()
                .collect(),
            classifiers: connectome
                .list_classifiers()
                .await
                .expect("classifiers")
                .into_iter()
                .map(|c| c.classifier_id)
                .collect(),
            mappings: {
                let mut mappings = std::collections::BTreeMap::new();
                for id in &live_areas {
                    let properties = connectome
                        .get_cortical_area_properties(id)
                        .await
                        .expect("properties");
                    let dst = properties
                        .get("cortical_mapping_dst")
                        .cloned()
                        .unwrap_or(Value::Null);
                    // An area with no mappings reads as null or as an empty object.
                    let text = match dst.as_object() {
                        Some(map) if map.is_empty() => "null".to_string(),
                        _ => dst.to_string(),
                    };
                    mappings.insert(id.clone(), text);
                }
                mappings
            },
            outgoing_synapses: {
                let mut counts = std::collections::BTreeMap::new();
                for id in &live_areas {
                    let info = connectome.get_cortical_area(id).await.expect("area");
                    counts.insert(id.clone(), info.outgoing_synapse_count);
                }
                counts
            },
        }
    }

    async fn region_by_name(&self, name: &str) -> feagi_services::types::BrainRegionInfo {
        self.state
            .connectome_service
            .list_brain_regions()
            .await
            .expect("regions")
            .into_iter()
            .find(|r| r.name == name)
            .unwrap_or_else(|| panic!("region '{name}' not found"))
    }

    /// Id of the area named `name` (guest Custom/Memory ids are always remapped on import).
    async fn area_id(&self, name: &str) -> String {
        self.state
            .connectome_service
            .list_cortical_areas()
            .await
            .expect("areas")
            .into_iter()
            .find(|a| a.name == name)
            .unwrap_or_else(|| panic!("area '{name}' not found"))
            .cortical_id
    }

    async fn modulator_names(&self) -> BTreeSet<String> {
        self.snapshot().await.modulators
    }
}

#[derive(Debug, PartialEq, Eq)]
struct HostSnapshot {
    areas: BTreeSet<String>,
    regions: BTreeSet<String>,
    region_members: std::collections::BTreeMap<String, Vec<String>>,
    modulators: BTreeSet<String>,
    morphologies: BTreeSet<String>,
    classifiers: BTreeSet<String>,
    /// Each area's `cortical_mapping_dst`, as text.
    mappings: std::collections::BTreeMap<String, String>,
    /// Outgoing synapses of each live area.
    outgoing_synapses: std::collections::BTreeMap<String, usize>,
}

// ---------------------------------------------------------------------------------------------
// Guest builder
// ---------------------------------------------------------------------------------------------

fn function_morphology() -> Morphology {
    Morphology {
        morphology_type: MorphologyType::Functions,
        parameters: MorphologyParameters::Functions {},
        class: "core".to_string(),
    }
}

fn empty_guest() -> RuntimeGenome {
    let mut morphologies = MorphologyRegistry::new();
    morphologies.add_morphology("projector".to_string(), function_morphology());
    RuntimeGenome {
        metadata: GenomeMetadata {
            genome_id: "guest".to_string(),
            genome_title: GUEST_TITLE.to_string(),
            genome_description: String::new(),
            version: "3.0".to_string(),
            timestamp: 0.0,
            brain_regions_root: None,
        },
        cortical_areas: HashMap::new(),
        brain_regions: HashMap::new(),
        classifiers: HashMap::new(),
        io_plates: HashMap::new(),
        morphologies,
        modulators: ModulatorRegistry::new(),
        physiology: PhysiologyConfig::default(),
        signatures: GenomeSignatures {
            genome: String::new(),
            blueprint: String::new(),
            physiology: String::new(),
            morphologies: None,
        },
        stats: GenomeStats::default(),
        change_history: Vec::new(),
    }
}

fn guest_area(id: CorticalID, name: &str, kind: CorticalAreaType, x: i32) -> CorticalArea {
    let mut area = CorticalArea::new(
        id,
        0,
        name.to_string(),
        CorticalAreaDimensions::new(1, 1, 1).expect("dimensions"),
        GenomeCoordinate3D::new(x, 0, 0),
        kind,
    )
    .expect("guest area");
    if matches!(kind, CorticalAreaType::Memory(_)) {
        area.properties
            .insert("is_mem_type".to_string(), json!(true));
        area.properties
            .insert("temporal_depth".to_string(), json!(1));
    }
    area
}

fn custom_kind() -> CorticalAreaType {
    CorticalAreaType::Custom(CustomCorticalType::LeakyIntegrateFire)
}

fn memory_kind() -> CorticalAreaType {
    CorticalAreaType::Memory(MemoryCorticalType::Memory)
}

fn add_area(genome: &mut RuntimeGenome, area: CorticalArea) {
    genome.cortical_areas.insert(area.cortical_id, area);
}

/// Add one mapping rule `src -> dst` (stored on the source area as `cortical_mapping_dst`).
fn add_mapping(
    genome: &mut RuntimeGenome,
    src: &CorticalID,
    dst: &CorticalID,
    morphology: &str,
    modulators: &[&str],
) {
    if !genome.morphologies.contains(morphology) {
        genome
            .morphologies
            .add_morphology(morphology.to_string(), function_morphology());
    }
    let area = genome.cortical_areas.get_mut(src).expect("source area");
    let entry = area
        .properties
        .entry("cortical_mapping_dst".to_string())
        .or_insert_with(|| json!({}));
    let mut rule = json!({ "morphology_id": morphology });
    if !modulators.is_empty() {
        rule["modulators"] = json!(modulators);
    }
    entry[dst.as_base_64()] = json!([rule]);
}

/// A guest region with the given parent (None for the guest root) and member areas.
fn add_region(
    genome: &mut RuntimeGenome,
    name: &str,
    parent: Option<&str>,
    areas: &[&CorticalID],
) -> String {
    let id = new_region_id();
    let mut properties = HashMap::new();
    if let Some(parent) = parent {
        properties.insert("parent_region_id".to_string(), json!(parent));
    }
    let region = BrainRegion::new(
        RegionID::from_string(&id).expect("region id"),
        name.to_string(),
        RegionType::Undefined,
    )
    .expect("region")
    .with_areas(areas.iter().map(|a| **a))
    .with_properties(properties);
    genome.brain_regions.insert(id.clone(), region);
    id
}

fn add_guest_root(genome: &mut RuntimeGenome, areas: &[&CorticalID]) -> String {
    let id = new_region_id();
    let region = BrainRegion::new(
        RegionID::from_string(&id).expect("root id"),
        ROOT_BRAIN_REGION_NAME.to_string(),
        RegionType::Undefined,
    )
    .expect("root")
    .with_areas(areas.iter().map(|a| **a));
    genome.brain_regions.insert(id.clone(), region);
    genome.metadata.brain_regions_root = Some(id.clone());
    id
}

/// Guest-owned modulator `name` of `kind` with driver serial 0, plus an area `src` that
/// subscribes to it, with rules `src -> dst` and `src -> driver` carrying the modulator.
fn add_owned_modulator(
    genome: &mut RuntimeGenome,
    name: &str,
    kind: ModulatorKind,
    src: &CorticalID,
    dst: &CorticalID,
    subscribe_area: bool,
) {
    let driver = CorticalID::modulator_driver(0);
    add_area(
        genome,
        guest_area(driver, name, CorticalAreaType::Modulator, 0),
    );
    genome.modulators.insert(
        name.to_string(),
        ModulatorInstance {
            kind,
            magnitude_percent: 100.0,
            effect_duration_bursts: 1,
            rest_bursts: 0,
            graded: false,
            full_scale_potential: None,
            driver_cortical_id: driver,

            recency_window_bursts: None,
        },
    );
    add_mapping(genome, src, dst, "projector", &[name]);
    add_mapping(genome, src, &driver, "projector", &[name]);
    if subscribe_area {
        genome
            .cortical_areas
            .get_mut(src)
            .expect("subscriber")
            .properties
            .insert("modulators".to_string(), json!([name]));
    }
}

fn count(response: &HandlerResponse, key: &str) -> u64 {
    response
        .get(key)
        .and_then(Value::as_u64)
        .unwrap_or_else(|| panic!("response lacks numeric '{key}': {response:?}"))
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

/// (1) Nested guest regions and a memory area: the tree is recreated under the amalgamation
/// region and every area lands in its mapped region.
#[tokio::test]
async fn nested_regions_with_memory_area_are_recreated() {
    let brain = build_host(1_000_000).await;
    let top_area = cortical_id(b'c', b'a');
    let left_area = cortical_id(b'c', b'b');
    let deep_memory = cortical_id(b'm', b'c');
    let mut guest = empty_guest();
    add_area(
        &mut guest,
        guest_area(top_area, "top_area", custom_kind(), 0),
    );
    add_area(
        &mut guest,
        guest_area(left_area, "left_area", custom_kind(), 4),
    );
    add_area(
        &mut guest,
        guest_area(deep_memory, "deep_memory", memory_kind(), 8),
    );
    add_mapping(&mut guest, &top_area, &left_area, "projector", &[]);
    let root = add_guest_root(&mut guest, &[]);
    let top = add_region(&mut guest, "top", Some(&root), &[&top_area]);
    add_region(&mut guest, "left", Some(&top), &[&left_area]);
    let right = add_region(&mut guest, "right", Some(&top), &[]);
    add_region(&mut guest, "deep", Some(&right), &[&deep_memory]);

    let before = brain.snapshot().await;
    let (amalgamation_id, result) = brain
        .augment(&guest, AmalgamationSource::ExternalGenome)
        .await;
    let response = result.expect("augment succeeds");

    assert_eq!(count(&response, "created_sub_region_count"), 3);
    assert_eq!(count(&response, "imported_new_area_count"), 3);
    assert_eq!(count(&response, "imported_cortical_mappings"), 1);
    assert_eq!(count(&response, "skipped_cortical_mappings"), 0);
    assert!(brain.pending_cleared());
    assert_eq!(brain.last_history_status().as_deref(), Some("confirmed"));

    let amalgamation = brain
        .state
        .connectome_service
        .get_brain_region(&amalgamation_id)
        .await
        .unwrap();
    assert_eq!(
        amalgamation.parent_id.as_deref(),
        Some(brain.root_id.as_str())
    );
    assert_eq!(amalgamation.name, GUEST_TITLE);
    // The single top-level guest region maps onto the amalgamation region itself.
    let top_id = brain.area_id("top_area").await;
    let left_id = brain.area_id("left_area").await;
    let deep_id = brain.area_id("deep_memory").await;
    assert!(
        amalgamation.cortical_areas.contains(&top_id),
        "{amalgamation:?}"
    );

    let left = brain.region_by_name("left").await;
    let right = brain.region_by_name("right").await;
    let deep = brain.region_by_name("deep").await;
    assert_eq!(left.parent_id.as_deref(), Some(amalgamation_id.as_str()));
    assert_eq!(right.parent_id.as_deref(), Some(amalgamation_id.as_str()));
    assert_eq!(deep.parent_id.as_deref(), Some(right.region_id.as_str()));
    assert_eq!(left.cortical_areas, vec![left_id.clone()]);
    assert_eq!(deep.cortical_areas, vec![deep_id.clone()]);

    let memory = brain
        .state
        .connectome_service
        .get_cortical_area(&deep_id)
        .await
        .unwrap();
    assert_eq!(memory.cortical_type, "memory");

    // Nothing was placed in the host root by the import.
    let after = brain.snapshot().await;
    assert_eq!(
        after.region_members[&brain.root_id],
        before.region_members[&brain.root_id]
    );
    // The host is otherwise unchanged.
    assert!(before.areas.is_subset(&after.areas));
    assert_eq!(before.modulators, after.modulators);
}

/// (2) A guest modulator whose name collides with a host modulator is renamed
/// `name (Title)`; every reference follows and no guest mapping is dropped.
#[tokio::test]
async fn colliding_modulator_is_renamed_and_no_mapping_is_dropped() {
    let brain = build_host(1_000_000).await;
    let src = cortical_id(b'c', b'a');
    let dst = cortical_id(b'c', b'b');
    let mut guest = empty_guest();
    add_area(&mut guest, guest_area(src, "src", custom_kind(), 0));
    add_area(&mut guest, guest_area(dst, "dst", custom_kind(), 4));
    add_owned_modulator(
        &mut guest,
        "shared",
        ModulatorKind::Reward,
        &src,
        &dst,
        false,
    );
    add_region(&mut guest, "block", None, &[&src, &dst]);

    let (_, result) = brain
        .augment(&guest, AmalgamationSource::ExternalGenome)
        .await;
    let response = result.expect("augment succeeds");

    let renamed = format!("shared ({GUEST_TITLE})");
    let notices = response["modulator_notices"].as_array().expect("notices");
    assert!(
        notices
            .iter()
            .any(|n| n.as_str().is_some_and(|s| s.contains(&renamed))),
        "{notices:?}"
    );
    assert_eq!(count(&response, "imported_modulator_count"), 1);
    // src -> dst and src -> driver: both land.
    assert_eq!(count(&response, "imported_cortical_mappings"), 2);
    assert_eq!(count(&response, "skipped_cortical_mappings"), 0);
    assert_eq!(
        brain.modulator_names().await,
        BTreeSet::from(["shared".to_string(), renamed.clone()])
    );
    let area = brain
        .state
        .connectome_service
        .get_cortical_area(&brain.area_id("src").await)
        .await
        .unwrap();
    let mapping = area.properties["cortical_mapping_dst"].to_string();
    assert!(mapping.contains(&renamed), "{mapping}");
}

/// (3) A same-brain clone reuses the host modulator of the same name (no new modulator, no
/// rename) and still maps into the host driver.
#[tokio::test]
async fn same_brain_clone_reuses_host_modulator() {
    let brain = build_host(1_000_000).await;
    let src = cortical_id(b'c', b'a');
    let dst = cortical_id(b'c', b'b');
    let mut guest = empty_guest();
    add_area(&mut guest, guest_area(src, "src", custom_kind(), 0));
    add_area(&mut guest, guest_area(dst, "dst", custom_kind(), 4));
    add_owned_modulator(
        &mut guest,
        "shared",
        ModulatorKind::Reward,
        &src,
        &dst,
        false,
    );
    add_region(&mut guest, "block", None, &[&src, &dst]);
    let host_driver = brain
        .state
        .genome_service
        .get_modulator("shared")
        .await
        .unwrap()["driver_cortical_id"]
        .as_str()
        .unwrap()
        .to_string();

    let (_, result) = brain
        .augment(&guest, AmalgamationSource::SameBrainClone)
        .await;
    let response = result.expect("augment succeeds");

    assert_eq!(count(&response, "imported_modulator_count"), 0);
    assert_eq!(count(&response, "skipped_cortical_mappings"), 0);
    assert_eq!(count(&response, "imported_cortical_mappings"), 2);
    assert_eq!(
        brain.modulator_names().await,
        BTreeSet::from(["shared".to_string()])
    );
    let notices = response["modulator_notices"].as_array().unwrap();
    assert!(
        notices.iter().any(|n| n
            .as_str()
            .is_some_and(|s| s.starts_with("Reused existing modulator"))),
        "{notices:?}"
    );
    let area = brain
        .state
        .connectome_service
        .get_cortical_area(&brain.area_id("src").await)
        .await
        .unwrap();
    assert!(
        area.properties["cortical_mapping_dst"]
            .get(&host_driver)
            .is_some(),
        "src must map into the host driver {host_driver}: {}",
        area.properties["cortical_mapping_dst"]
    );
}

fn classifier_guest(sample_input: CorticalID, class_input: CorticalID) -> RuntimeGenome {
    let sample_memory = cortical_id(b'm', b's');
    let class_memory = cortical_id(b'm', b'k');
    let error = cortical_id(b'c', b'e');
    let correct = cortical_id(b'c', b'g');
    let class_output = cortical_id(b'c', b'o');
    let mut guest = empty_guest();
    add_area(
        &mut guest,
        guest_area(sample_input, "sample_in", custom_kind(), 0),
    );
    add_area(
        &mut guest,
        guest_area(class_input, "class_in", custom_kind(), 4),
    );
    for (id, name, kind, role) in [
        (
            sample_memory,
            "sample_memory",
            memory_kind(),
            "sample_memory",
        ),
        (class_memory, "class_memory", memory_kind(), "class_memory"),
        (error, "error", custom_kind(), "error"),
        (correct, "correct", custom_kind(), "correct"),
        (class_output, "class_out", custom_kind(), "class_output"),
    ] {
        let mut area = guest_area(id, name, kind, 8);
        area.properties
            .insert("classifier_assembly".to_string(), json!(true));
        area.properties
            .insert("classifier_role".to_string(), json!(role));
        add_area(&mut guest, area);
    }
    add_mapping(
        &mut guest,
        &sample_input,
        &sample_memory,
        "classifier_sample",
        &[],
    );
    add_mapping(
        &mut guest,
        &class_input,
        &class_memory,
        "classifier_class",
        &[],
    );
    add_mapping(
        &mut guest,
        &sample_memory,
        &class_memory,
        "associative_memory",
        &[],
    );
    // An associative mapping must carry its plasticity keys.
    let rule = &mut guest
        .cortical_areas
        .get_mut(&sample_memory)
        .expect("sample memory")
        .properties
        .get_mut("cortical_mapping_dst")
        .expect("dst map")[class_memory.as_base_64()][0];
    for (key, value) in [
        ("plasticity_constant", json!(1.0)),
        ("ltp_multiplier", json!(1.0)),
        ("ltd_multiplier", json!(1.0)),
        ("plasticity_window", json!(10)),
    ] {
        rule[key] = value;
    }
    let region = add_region(
        &mut guest,
        "block",
        None,
        &[
            &sample_input,
            &class_input,
            &sample_memory,
            &class_memory,
            &error,
            &correct,
            &class_output,
        ],
    );
    let classifier_id = new_region_id();
    guest.classifiers.insert(
        classifier_id.clone(),
        Classifier {
            classifier_id,
            name: "guest_classifier".to_string(),
            parent_region_id: region,
            coordinates_3d: [0, 0, 0],
            sample_area_ids: vec![sample_input.as_base_64()],
            class_bindings: vec![ClassifierClassBinding {
                class_area_id: class_input.as_base_64(),
                class_output_area_id: class_output.as_base_64(),
            }],
            sample_memory_id: sample_memory.as_base_64(),
            class_memory_id: class_memory.as_base_64(),
            error_area_id: error.as_base_64(),
            correct_area_id: correct.as_base_64(),
            reward_training: false,
            answer_feedback_area_id: None,
            reward_modulator_ids: Vec::new(),
            answer_latency_bursts: 0,
            learn_area_id: None,
            confidence_area_id: None,
            properties: HashMap::new(),
        },
    );
    guest
}

/// (4) A guest classifier gets a fresh classifier id and remapped areas, and the
/// `classifier_sample` / `classifier_class` mapping rules are accepted although the classifier
/// record does not exist yet (the handler upserts classifiers last).
#[tokio::test]
async fn classifier_is_imported_with_fresh_id_and_remapped_areas() {
    let brain = build_host(1_000_000).await;
    let guest = classifier_guest(cortical_id(b'c', b'a'), cortical_id(b'c', b'b'));
    let guest_classifier = guest.classifiers.values().next().unwrap().clone();

    let (amalgamation_id, result) = brain
        .augment(&guest, AmalgamationSource::ExternalGenome)
        .await;
    let response = result.expect("augment succeeds");

    // Every guest Custom/Memory area (7) is given a fresh id.
    assert_eq!(count(&response, "guest_custom_memory_id_remap_count"), 7);
    assert_eq!(count(&response, "imported_classifier_count"), 1);
    let classifiers = brain
        .state
        .connectome_service
        .list_classifiers()
        .await
        .unwrap();
    assert_eq!(classifiers.len(), 1);
    let imported = &classifiers[0];
    assert_ne!(imported.classifier_id, guest_classifier.classifier_id);
    assert_eq!(imported.parent_region_id, amalgamation_id);
    assert_ne!(imported.sample_memory_id, guest_classifier.sample_memory_id);
    assert_ne!(imported.class_memory_id, guest_classifier.class_memory_id);
    assert_ne!(imported.sample_area_ids, guest_classifier.sample_area_ids);
    assert_eq!(
        imported.sample_area_ids,
        vec![brain.area_id("sample_in").await]
    );
    assert_eq!(
        imported.sample_memory_id,
        brain.area_id("sample_memory").await
    );
    assert_eq!(
        imported.class_memory_id,
        brain.area_id("class_memory").await
    );
    assert_eq!(imported.error_area_id, brain.area_id("error").await);
    assert_eq!(
        imported.class_bindings,
        vec![ClassifierClassBinding {
            class_area_id: brain.area_id("class_in").await,
            class_output_area_id: brain.area_id("class_out").await,
        }]
    );
    // The host's own areas are untouched.
    for id in &brain.host_area_ids {
        assert!(brain
            .state
            .connectome_service
            .cortical_area_exists(id)
            .await
            .unwrap());
    }
    // Finding (4): update_cortical_mapping accepted the classifier_sample / classifier_class
    // rules before the classifier existed: all three guest rules were imported, none skipped.
    assert_eq!(count(&response, "imported_cortical_mappings"), 3);
    assert_eq!(count(&response, "skipped_cortical_mappings"), 0);
}

fn colliding_modulator_guest() -> RuntimeGenome {
    // Guest `shared` is a leak modulator; the host `shared` is a reward modulator.
    let src = cortical_id(b'c', b'a');
    let dst = cortical_id(b'c', b'b');
    let mut guest = empty_guest();
    add_area(&mut guest, guest_area(src, "src", custom_kind(), 0));
    add_area(&mut guest, guest_area(dst, "dst", custom_kind(), 4));
    add_owned_modulator(&mut guest, "shared", ModulatorKind::Leak, &src, &dst, true);
    add_region(&mut guest, "block", None, &[&src, &dst]);
    guest
}

/// (5a) A same-brain clone whose modulator has another type than the host one cannot reuse it.
/// The plan fails before anything is created: pending is cleared, the host is unchanged.
#[tokio::test]
async fn type_mismatched_reuse_fails_cleanly() {
    let brain = build_host(1_000_000).await;
    let before = brain.snapshot().await;
    let (_, result) = brain
        .augment(
            &colliding_modulator_guest(),
            AmalgamationSource::SameBrainClone,
        )
        .await;
    let error = result.expect_err("type mismatch must fail");
    assert!(
        error.message.contains("cannot be reused"),
        "{}",
        error.message
    );
    assert!(brain.pending_cleared());
    assert_eq!(brain.last_history_status().as_deref(), Some("cancelled"));
    assert_eq!(brain.snapshot().await, before);
}

/// (5b) A failure after the import started undoes everything created before it: the
/// amalgamation region, its sub-regions, the owned modulator and the areas. Pending is cleared
/// and the host is exactly as before. The failure is a guest area that subscribes to a synaptic
/// modulator, which the service rejects only after regions, modulators and areas exist.
#[tokio::test]
async fn failure_mid_import_rolls_everything_back() {
    let brain = build_host(1_000_000).await;
    let src = cortical_id(b'c', b'a');
    let dst = cortical_id(b'c', b'b');
    let mut guest = empty_guest();
    add_area(&mut guest, guest_area(src, "src", custom_kind(), 0));
    add_area(&mut guest, guest_area(dst, "dst", custom_kind(), 4));
    add_owned_modulator(&mut guest, "boost", ModulatorKind::Reward, &src, &dst, true);
    let root = add_guest_root(&mut guest, &[]);
    let top = add_region(&mut guest, "top", Some(&root), &[&src]);
    add_region(&mut guest, "inner", Some(&top), &[&dst]);

    let before = brain.snapshot().await;
    let (_, result) = brain
        .augment(&guest, AmalgamationSource::ExternalGenome)
        .await;
    let error = result.expect_err("import must fail");
    assert!(error.message.contains("subscribe"), "{}", error.message);
    assert!(
        !error.message.contains("Rollback could not remove"),
        "{}",
        error.message
    );
    assert!(brain.pending_cleared());
    assert_eq!(brain.last_history_status().as_deref(), Some("cancelled"));
    assert_eq!(brain.snapshot().await, before, "host must be unchanged");
}

/// (6) A guest with Custom and Memory areas listed in its root region: they go into the
/// amalgamation region (never the host root), the memory twin resolves, and nothing is
/// "recovered" (the stray-area repair only runs on genome load and connectome apply).
#[tokio::test]
async fn guest_root_custom_memory_areas_land_in_circuit_and_twin_resolves() {
    let brain = build_host(1_000_000).await;
    let upstream = cortical_id(b'c', b'a');
    let memory = cortical_id(b'm', b'b');
    let mut guest = empty_guest();
    add_area(
        &mut guest,
        guest_area(upstream, "upstream", custom_kind(), 0),
    );
    add_area(&mut guest, guest_area(memory, "memory", memory_kind(), 4));
    add_mapping(&mut guest, &upstream, &memory, "episodic_memory", &[]);
    add_guest_root(&mut guest, &[&upstream, &memory]);

    let (amalgamation_id, result) = brain
        .augment(&guest, AmalgamationSource::ExternalGenome)
        .await;
    let response = result.expect("augment succeeds");

    assert_eq!(count(&response, "created_sub_region_count"), 0);
    assert_eq!(count(&response, "imported_cortical_mappings"), 1);
    let circuit = brain
        .state
        .connectome_service
        .get_brain_region(&amalgamation_id)
        .await
        .unwrap();
    let upstream_id = brain.area_id("upstream").await;
    let memory_id = brain.area_id("memory").await;
    assert!(circuit.cortical_areas.contains(&upstream_id));
    assert!(circuit.cortical_areas.contains(&memory_id));
    let host_root = brain
        .state
        .connectome_service
        .get_brain_region(&brain.root_id)
        .await
        .unwrap();
    for id in [&upstream_id, &memory_id] {
        assert!(
            !host_root.cortical_areas.contains(id),
            "{id} joined the host root"
        );
    }
    let regions = brain
        .state
        .connectome_service
        .list_brain_regions()
        .await
        .unwrap();
    assert!(
        regions.iter().all(|r| r.name != "Recovered Areas"),
        "augment must not need the stray repair"
    );

    let memory_info = brain
        .state
        .connectome_service
        .get_cortical_area(&memory_id)
        .await
        .unwrap();
    let twin_id = memory_info.properties["memory_twin_areas"][upstream_id.as_str()]
        .as_str()
        .expect("twin is indexed on the memory area")
        .to_string();
    assert!(brain
        .state
        .connectome_service
        .cortical_area_exists(&twin_id)
        .await
        .unwrap());
    let twin_home = regions
        .iter()
        .find(|r| r.cortical_areas.contains(&twin_id))
        .expect("twin belongs to a region");
    assert_ne!(twin_home.region_id, brain.root_id);
}

/// Probe: deleting a modulator (as the rollback does) must not leave its driver listed in the
/// host root region.
#[tokio::test]
async fn deleted_modulator_driver_leaves_no_stale_root_member() {
    let brain = build_host(1_000_000).await;
    brain
        .state
        .genome_service
        .create_modulator("scratch".to_string(), reward_write())
        .await
        .unwrap();
    brain
        .state
        .genome_service
        .delete_modulator("scratch", true)
        .await
        .unwrap();
    let root = brain
        .state
        .connectome_service
        .get_brain_region(&brain.root_id)
        .await
        .unwrap();
    let live: BTreeSet<String> = brain
        .state
        .connectome_service
        .get_cortical_area_ids()
        .await
        .unwrap()
        .into_iter()
        .collect();
    let stale: Vec<_> = root
        .cortical_areas
        .iter()
        .filter(|id| !live.contains(*id))
        .collect();
    assert!(stale.is_empty(), "stale root members {stale:?}");
}

/// A guest region's designated ports carry `port_encoding` entries. After the import the host
/// region holds both, under the new (remapped) area ids, each with its own source, in the live
/// region and in the saved genome.
#[tokio::test]
async fn port_encoding_arrives_on_the_host_region_with_sources_and_remapped_keys() {
    let brain = build_host(1_000_000).await;
    let port_in = cortical_id(b'c', b'a');
    let port_out = cortical_id(b'c', b'b');
    let mut guest = empty_guest();
    add_area(&mut guest, guest_area(port_in, "port_in", custom_kind(), 0));
    add_area(
        &mut guest,
        guest_area(port_out, "port_out", custom_kind(), 4),
    );
    let root = add_guest_root(&mut guest, &[]);
    let circuit = add_region(&mut guest, "circuit", Some(&root), &[&port_in, &port_out]);
    let wiring = json!({
        "kind": "Percentage", "signed": false, "frame": "Absolute",
        "positioning": "Linear", "source": "wiring"
    });
    let author = json!({
        "kind": "SignedPercentage", "signed": true, "frame": null,
        "positioning": "Fractional", "source": "author"
    });
    {
        let region = guest
            .brain_regions
            .get_mut(&circuit)
            .expect("guest circuit");
        region.properties.insert(
            "designated_inputs".to_string(),
            json!([port_in.as_base_64()]),
        );
        region.properties.insert(
            "designated_outputs".to_string(),
            json!([port_out.as_base_64()]),
        );
        region.properties.insert(
            "port_encoding".to_string(),
            json!({ port_in.as_base_64(): wiring.clone(), port_out.as_base_64(): author.clone() }),
        );
    }

    let (amalgamation_id, result) = brain
        .augment(&guest, AmalgamationSource::ExternalGenome)
        .await;
    result.expect("augment succeeds");

    // Guest custom ids are remapped on import; the entries follow the new ids.
    let new_in = brain.area_id("port_in").await;
    let new_out = brain.area_id("port_out").await;
    assert_ne!(new_in, port_in.as_base_64());
    let expected = json!({ new_in.clone(): wiring, new_out.clone(): author });

    let host = brain
        .state
        .connectome_service
        .get_brain_region(&amalgamation_id)
        .await
        .unwrap();
    assert_eq!(host.properties["port_encoding"], expected, "live region");

    let saved = brain
        .state
        .genome_service
        .save_genome(feagi_services::types::SaveGenomeParams {
            genome_id: None,
            genome_title: None,
        })
        .await
        .unwrap();
    let saved: Value = serde_json::from_str(&saved).unwrap();
    let saved_region = &saved["brain_regions"][&amalgamation_id];
    let saved_encoding = saved_region
        .get("port_encoding")
        .or_else(|| saved_region["properties"].get("port_encoding"))
        .expect("saved genome keeps port_encoding");
    assert_eq!(*saved_encoding, expected, "saved genome");
}

// ---------------------------------------------------------------------------------------------
// Fit plan (areas created at fitted sizes)
// ---------------------------------------------------------------------------------------------

/// `(name, dimensions)` of an area passed to `create_cortical_areas`.
type CreatedArea = (String, (usize, usize, usize));

/// Delegates to a real service and records what the import asks of it.
struct RecordingGenomeService {
    inner: Arc<dyn GenomeService + Send + Sync>,
    /// `(name, dimensions)` of every area passed to `create_cortical_areas`.
    created: parking_lot::Mutex<Vec<CreatedArea>>,
    /// Ids passed to `update_cortical_area` (the only path that can resize or rebuild an area).
    updated: parking_lot::Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl GenomeService for RecordingGenomeService {
    async fn load_genome(
        &self,
        params: feagi_services::types::LoadGenomeParams,
    ) -> feagi_services::ServiceResult<feagi_services::types::GenomeInfo> {
        self.inner.load_genome(params).await
    }
    async fn save_genome(
        &self,
        params: feagi_services::types::SaveGenomeParams,
    ) -> feagi_services::ServiceResult<String> {
        self.inner.save_genome(params).await
    }
    async fn export_region_genome(
        &self,
        region_id: String,
    ) -> feagi_services::ServiceResult<String> {
        self.inner.export_region_genome(region_id).await
    }
    async fn get_genome_info(
        &self,
    ) -> feagi_services::ServiceResult<feagi_services::types::GenomeInfo> {
        self.inner.get_genome_info().await
    }
    async fn validate_genome(&self, json_str: String) -> feagi_services::ServiceResult<bool> {
        self.inner.validate_genome(json_str).await
    }
    async fn reset_connectome(&self) -> feagi_services::ServiceResult<()> {
        self.inner.reset_connectome().await
    }
    async fn update_cortical_area(
        &self,
        cortical_id: &str,
        changes: HashMap<String, Value>,
    ) -> feagi_services::ServiceResult<feagi_services::types::CorticalAreaInfo> {
        self.updated.lock().push(cortical_id.to_string());
        self.inner.update_cortical_area(cortical_id, changes).await
    }
    async fn create_cortical_areas(
        &self,
        params: Vec<CreateCorticalAreaParams>,
    ) -> feagi_services::ServiceResult<Vec<feagi_services::types::CorticalAreaInfo>> {
        self.created
            .lock()
            .extend(params.iter().map(|p| (p.name.clone(), p.dimensions)));
        self.inner.create_cortical_areas(params).await
    }
    async fn list_modulator_types(&self) -> feagi_services::ServiceResult<Vec<String>> {
        self.inner.list_modulator_types().await
    }
    async fn list_modulators(&self) -> feagi_services::ServiceResult<Value> {
        self.inner.list_modulators().await
    }
    async fn get_modulator(&self, id: &str) -> feagi_services::ServiceResult<Value> {
        self.inner.get_modulator(id).await
    }
    async fn create_modulator(
        &self,
        id: String,
        write: ModulatorWrite,
    ) -> feagi_services::ServiceResult<Value> {
        self.inner.create_modulator(id, write).await
    }
    async fn update_modulator(
        &self,
        id: &str,
        write: ModulatorWrite,
    ) -> feagi_services::ServiceResult<Value> {
        self.inner.update_modulator(id, write).await
    }
    async fn rename_modulator(
        &self,
        old_id: &str,
        new_id: String,
    ) -> feagi_services::ServiceResult<()> {
        self.inner.rename_modulator(old_id, new_id).await
    }
    async fn modulator_usage(&self, id: &str) -> feagi_services::ServiceResult<Value> {
        self.inner.modulator_usage(id).await
    }
    async fn delete_modulator(&self, id: &str, force: bool) -> feagi_services::ServiceResult<()> {
        self.inner.delete_modulator(id, force).await
    }
    async fn set_simulation_timestep(&self, timestep_s: f64) -> feagi_services::ServiceResult<f64> {
        self.inner.set_simulation_timestep(timestep_s).await
    }
}

/// Wrap the host's genome service in a recorder; returns it for inspection.
fn record_genome_service(brain: &mut TestBrain) -> Arc<RecordingGenomeService> {
    let recorder = Arc::new(RecordingGenomeService {
        inner: Arc::clone(&brain.state.genome_service),
        created: parking_lot::Mutex::new(Vec::new()),
        updated: parking_lot::Mutex::new(Vec::new()),
    });
    brain.state.genome_service = recorder.clone();
    recorder
}

fn sized_area(id: CorticalID, name: &str, x: i32, width: u32) -> CorticalArea {
    let mut area = guest_area(id, name, custom_kind(), x);
    area.dimensions = CorticalAreaDimensions::new(width, 1, 1).expect("dimensions");
    area
}

fn fit_plan_json(id: &CorticalID, dimensions: [u32; 3]) -> Value {
    json!({ "areas": [{ "cortical_id": id.as_base_64(), "dimensions": dimensions }] })
}

/// Keys of the response that carry counts and messages (the rest are random ids).
fn stable_summary(response: &HandlerResponse) -> BTreeSet<String> {
    response
        .iter()
        .filter(|(key, value)| {
            value.is_number() || *key == "message" || *key == "modulator_notices"
        })
        .map(|(key, value)| format!("{key}={value}"))
        .collect()
}

fn fit_guest() -> (RuntimeGenome, CorticalID) {
    let port = cortical_id(b'c', b'p');
    let other = cortical_id(b'c', b'q');
    let mut guest = empty_guest();
    add_area(&mut guest, sized_area(port, "port_area", 0, 12));
    add_area(&mut guest, sized_area(other, "other_area", 16, 3));
    add_mapping(&mut guest, &port, &other, "projector", &[]);
    (guest, port)
}

/// (a) A 12x1x1 guest area with a 14x1x1 plan is created 14x1x1, and the import never calls
/// `update_cortical_area` (the only route to a resize and its neuron/synapse rebuild).
#[tokio::test]
async fn fit_plan_creates_area_at_fitted_size_without_rebuild() {
    let mut brain = build_host(1_000_000).await;
    let recorder = record_genome_service(&mut brain);
    let (guest, port) = fit_guest();

    let (_, result) = brain
        .augment_with_plan(
            &guest,
            AmalgamationSource::ExternalGenome,
            Some(fit_plan_json(&port, [14, 1, 1])),
        )
        .await;
    let response = result.expect("augment succeeds");
    assert_eq!(count(&response, "imported_new_area_count"), 2);
    assert_eq!(count(&response, "imported_cortical_mappings"), 1);

    let created = recorder.created.lock().clone();
    assert!(
        created.contains(&("port_area".to_string(), (14, 1, 1))),
        "created at fitted size: {created:?}"
    );
    assert!(
        created.contains(&("other_area".to_string(), (3, 1, 1))),
        "unplanned area keeps its size: {created:?}"
    );
    assert!(
        recorder.updated.lock().is_empty(),
        "no post-creation update (rebuild) path was entered: {:?}",
        recorder.updated.lock()
    );
    let live = brain
        .state
        .connectome_service
        .get_cortical_area(&brain.area_id("port_area").await)
        .await
        .unwrap();
    assert_eq!(live.dimensions, (14, 1, 1));
}

/// (b) No plan: nothing about the import changes. The summary equals the one from an explicit
/// empty plan, areas keep their published sizes, and the pending request is confirmed.
#[tokio::test]
async fn no_fit_plan_leaves_the_import_as_published() {
    let (guest, _) = fit_guest();

    let mut plain = build_host(1_000_000).await;
    let plain_recorder = record_genome_service(&mut plain);
    let (_, plain_result) = plain
        .augment(&guest, AmalgamationSource::ExternalGenome)
        .await;
    let plain_response = plain_result.expect("augment succeeds");

    let empty = build_host(1_000_000).await;
    let (_, empty_result) = empty
        .augment_with_plan(
            &guest,
            AmalgamationSource::ExternalGenome,
            Some(json!({ "areas": [] })),
        )
        .await;
    let empty_response = empty_result.expect("augment succeeds");

    assert_eq!(
        stable_summary(&plain_response),
        stable_summary(&empty_response)
    );
    assert_eq!(count(&plain_response, "imported_new_area_count"), 2);
    assert_eq!(count(&plain_response, "imported_cortical_mappings"), 1);
    let created = plain_recorder.created.lock().clone();
    assert!(
        created.contains(&("port_area".to_string(), (12, 1, 1))),
        "{created:?}"
    );
    assert!(plain.pending_cleared());
    assert_eq!(plain.last_history_status().as_deref(), Some("confirmed"));
}

/// (c) An invalid plan is refused with a clear error and the host is left exactly as it was.
#[tokio::test]
async fn invalid_fit_plans_are_refused_and_change_nothing() {
    let (mut guest, port) = fit_guest();
    let io_id = feagi_structures::genomic::cortical_area::IOCorticalAreaConfigurationFlag::Boolean
        .as_io_cortical_id(false, *b"tst", 0u8.into(), 0u8.into());
    let mut io = guest_area(io_id, "io_area", custom_kind(), 24);
    io.cortical_type = CorticalAreaType::BrainOutput(
        feagi_structures::genomic::cortical_area::IOCorticalAreaConfigurationFlag::Boolean,
    );
    add_area(&mut guest, io);
    let ghost = cortical_id(b'c', b'z');

    let cases = [
        (
            "unknown",
            fit_plan_json(&ghost, [2, 1, 1]),
            "not in the guest genome",
        ),
        ("zero", fit_plan_json(&port, [14, 0, 1]), "zero dimension"),
        ("io", fit_plan_json(&io_id, [6, 1, 1]), "IO area"),
        (
            "malformed",
            json!({ "areas": [{ "cortical_id": 7 }] }),
            "Invalid fit_plan",
        ),
    ];
    for (label, plan, expected) in cases {
        let brain = build_host(1_000_000).await;
        let before = brain.snapshot().await;
        let (_, result) = brain
            .augment_with_plan(&guest, AmalgamationSource::ExternalGenome, Some(plan))
            .await;
        let error = result.expect_err(label);
        assert!(
            format!("{error:?}").contains(expected),
            "{label}: expected '{expected}' in {error:?}"
        );
        assert_eq!(brain.pending_count(), 0, "{label}: nothing may be pending");
        assert_eq!(brain.snapshot().await, before, "{label}: host changed");
    }
}

/// The queued circuit footprint comes from the fitted genome. The guest circuit designates the
/// planned area as an input, so its plate width follows the area width: 12 wide gives a 16 wide
/// input plate, 14 wide gives 18 (input plate + gap + empty 5 wide output plate).
#[tokio::test]
async fn queued_circuit_size_is_derived_from_the_fitted_genome() {
    let (mut guest, port) = fit_guest();
    let root = add_guest_root(&mut guest, &[]);
    let circuit_id = new_region_id();
    let circuit = BrainRegion::new(
        RegionID::from_string(&circuit_id).expect("circuit id"),
        "guest_circuit".to_string(),
        RegionType::Undefined,
    )
    .expect("circuit")
    .with_areas([port])
    .with_properties(HashMap::from([
        ("parent_region_id".to_string(), json!(root)),
        ("designated_inputs".to_string(), json!([port.as_base_64()])),
    ]));
    guest.brain_regions.insert(circuit_id, circuit);

    let plain = build_host(1_000_000).await;
    plain
        .queue_with_plan(&guest, json!({ "areas": [] }))
        .await
        .expect("empty plan queues");
    assert_eq!(plain.pending_circuit_size(), [22, 1, 5]);

    let fitted = build_host(1_000_000).await;
    fitted
        .queue_with_plan(&guest, fit_plan_json(&port, [14, 1, 1]))
        .await
        .expect("plan queues");
    assert_eq!(fitted.pending_circuit_size(), [24, 1, 5]);
    assert_eq!(fitted.pending_count(), 1);
}

// ---------------------------------------------------------------------------------------------
// Fit plan wiring: adapter region, morphologies, mappings
// ---------------------------------------------------------------------------------------------

const STRIP: &str = "strip_one_to_one";

/// Host IO area of the given direction (`input` = sensor side) and width, in the root region.
/// Returns its base64 id.
async fn add_host_io(brain: &TestBrain, input: bool, width: usize) -> String {
    use feagi_structures::genomic::cortical_area::IOCorticalAreaConfigurationFlag::Boolean;
    let id = Boolean.as_io_cortical_id(input, *b"tst", 0u8.into(), 0u8.into());
    let mut params = host_area_params(&id, "host_io", &brain.root_id);
    params.dimensions = (width, 1, 1);
    brain
        .state
        .genome_service
        .create_cortical_areas(vec![params])
        .await
        .expect("host io area");
    id.as_base_64()
}

fn strip_rows(n: i32) -> Vec<Value> {
    (0..n).map(|i| json!([[i, 0, 0], [i, 0, 0]])).collect()
}

fn adapter_id() -> CorticalID {
    cortical_id(b'c', b'x')
}

fn rule() -> Value {
    json!({ "morphology_id": STRIP })
}

/// Port widened to `width`, one adapter area `width` wide, a one-to-one strip morphology with
/// `rows` rows, and mappings port -> adapter -> `io`.
fn wiring_plan(port: &CorticalID, io: &str, width: u32, rows: i32) -> Value {
    json!({
        "areas": [{ "cortical_id": port.as_base_64(), "dimensions": [width, 1, 1] }],
        "adapter": {
            "region_name": "block_adapter",
            "areas": [{
                "cortical_id": adapter_id().as_base_64(),
                "name": "adapter_a",
                "dimensions": [width, 1, 1],
            }],
        },
        "morphologies": [{ "name": STRIP, "patterns": strip_rows(rows) }],
        "mappings": [
            { "src": port.as_base_64(), "dst": adapter_id().as_base_64(), "rules": [rule()] },
            { "src": adapter_id().as_base_64(), "dst": io, "rules": [rule()] },
        ],
    })
}

/// (a) A 12 wide guest port with a 14 wide plan, one adapter area and a one-to-one strip morphology
/// of 14 rows, wired port -> adapter -> host IO: the port is created 14x1x1, no area is rebuilt,
/// and the adapter -> IO mapping holds 14 synapses. The adapter lands in its own region next to
/// the block's, not inside it.
#[tokio::test]
async fn plan_wiring_creates_adapter_and_wires_port_to_host_io() {
    let mut brain = build_host(1_000_000).await;
    let recorder = record_genome_service(&mut brain);
    let io = add_host_io(&brain, false, 14).await;
    let (guest, port) = fit_guest();

    let (_, result) = brain
        .augment_with_plan(
            &guest,
            AmalgamationSource::ExternalGenome,
            Some(wiring_plan(&port, &io, 14, 14)),
        )
        .await;
    let response = result.expect("augment succeeds");
    assert_eq!(count(&response, "plan_adapter_area_count"), 1);
    assert_eq!(count(&response, "plan_morphology_count"), 1);
    assert_eq!(count(&response, "plan_mapping_count"), 2);
    let reports = response["plan_mappings"].as_array().expect("reports");
    assert_eq!(reports[1]["dst"], json!(io));
    assert_eq!(reports[1]["synapse_count"], json!(14), "{reports:?}");

    let created = recorder.created.lock().clone();
    assert!(created.contains(&("port_area".to_string(), (14, 1, 1))));
    assert!(created.contains(&("adapter_a".to_string(), (14, 1, 1))));
    assert!(
        recorder.updated.lock().is_empty(),
        "no rebuild path entered"
    );

    let connectome = &brain.state.connectome_service;
    let adapter = connectome
        .get_cortical_area(&adapter_id().as_base_64())
        .await
        .expect("adapter area");
    assert_eq!(adapter.dimensions, (14, 1, 1));
    assert_eq!(adapter.outgoing_synapse_count, 14);
    let port_info = connectome
        .get_cortical_area(&brain.area_id("port_area").await)
        .await
        .unwrap();
    assert_eq!(port_info.dimensions, (14, 1, 1));
    assert_eq!(
        reports[0]["synapse_count"],
        json!(14),
        "port -> adapter strip"
    );
    assert!(port_info.outgoing_synapse_count >= 14);

    let adapter_region = brain.region_by_name("block_adapter").await;
    assert_eq!(
        adapter_region.cortical_areas,
        vec![adapter_id().as_base_64()]
    );
    let block_region = brain.region_by_name(GUEST_TITLE).await;
    assert!(!block_region
        .cortical_areas
        .contains(&adapter_id().as_base_64()));
    assert_eq!(
        adapter_region.parent_id.as_deref(),
        Some(brain.root_id.as_str())
    );
}

/// (b) Each bad plan is refused at queue with a 400 and nothing pending or changed.
#[tokio::test]
async fn invalid_wiring_plans_are_refused_at_queue() {
    let (guest, port) = fit_guest();
    let adapter = adapter_id().as_base_64();
    let ghost = cortical_id(b'c', b'z').as_base_64();
    let io_adapter = {
        use feagi_structures::genomic::cortical_area::IOCorticalAreaConfigurationFlag::Boolean;
        Boolean
            .as_io_cortical_id(true, *b"adp", 0u8.into(), 0u8.into())
            .as_base_64()
    };
    type PlanEdit<'a> = Box<dyn Fn(&mut Value) + 'a>;
    let cases: Vec<(&str, PlanEdit<'_>, &str)> = vec![
        (
            "unknown end",
            Box::new(|plan| plan["mappings"][1]["dst"] = json!(ghost)),
            "is not a guest area, an adapter area or an existing host area",
        ),
        (
            "io adapter area",
            Box::new(|plan| plan["adapter"]["areas"][0]["cortical_id"] = json!(io_adapter)),
            "is an IO area",
        ),
        (
            "duplicate morphology",
            Box::new(|plan| {
                let first = plan["morphologies"][0].clone();
                plan["morphologies"].as_array_mut().unwrap().push(first);
            }),
            "defined twice",
        ),
        (
            "guest morphology clash",
            Box::new(|plan| plan["morphologies"][0]["name"] = json!("projector")),
            "clashes with a guest or host morphology",
        ),
        (
            "host morphology clash",
            Box::new(|plan| plan["morphologies"][0]["name"] = json!("host_morph")),
            "clashes with a guest or host morphology",
        ),
        (
            "rows outside the host area (depth mismatch)",
            Box::new(|plan| {
                plan["mappings"][1]["dst"] = plan["mappings"][1]["dst"].clone();
            }),
            "is outside the destination area",
        ),
        (
            "unknown morphology",
            Box::new(|plan| plan["mappings"][0]["rules"] = json!([{ "morphology_id": "nope" }])),
            "uses morphology 'nope'",
        ),
        (
            "wildcard row",
            Box::new(|plan| {
                plan["morphologies"][0]["patterns"][0] = json!([["*", 0, 0], [0, 0, 0]])
            }),
            "Invalid fit_plan",
        ),
    ];
    for (label, edit, expected) in cases {
        let brain = build_host(1_000_000).await;
        brain
            .state
            .connectome_service
            .create_morphology("host_morph".to_string(), function_morphology())
            .await
            .expect("host morphology");
        // The host IO is 13 wide: the 14 row strip does not fit it (used by the depth case).
        let io = add_host_io(
            &brain,
            false,
            if label.starts_with("rows") { 13 } else { 14 },
        )
        .await;
        let mut plan = wiring_plan(&port, &io, 14, 14);
        edit(&mut plan);
        assert_ne!(adapter, io);
        let before = brain.snapshot().await;
        let (_, result) = brain
            .augment_with_plan(&guest, AmalgamationSource::ExternalGenome, Some(plan))
            .await;
        let error = result.expect_err(label);
        assert!(
            format!("{error:?}").contains(expected),
            "{label}: expected '{expected}' in {error:?}"
        );
        assert_eq!(brain.pending_count(), 0, "{label}: nothing may be pending");
        assert_eq!(brain.snapshot().await, before, "{label}: host changed");
    }
}

/// (c) A failure after areas, morphologies and the first mappings exist (a rule the mapping
/// service rejects) rolls everything back: area, region, mapping and morphology sets, the host IO's
/// outgoing mappings and the total synapse count are exactly as before.
#[tokio::test]
async fn failure_during_plan_wiring_rolls_everything_back() {
    let brain = build_host(1_000_000).await;
    let io_in = add_host_io(&brain, true, 14).await;
    let io_out = add_host_io(&brain, false, 14).await;
    let (guest, port) = fit_guest();
    let mut plan = wiring_plan(&port, &io_out, 14, 14);
    // Host IO (sensor side) -> adapter, then a mapping the service refuses (plasticity keys
    // missing), after everything else of the plan exists.
    plan["mappings"] = json!([
        { "src": port.as_base_64(), "dst": adapter_id().as_base_64(), "rules": [rule()] },
        { "src": io_in, "dst": adapter_id().as_base_64(), "rules": [rule()] },
        {
            "src": adapter_id().as_base_64(),
            "dst": io_out,
            "rules": [{ "morphology_id": STRIP, "plasticity_flag": true }],
        },
    ]);

    let before = brain.snapshot().await;
    let (_, result) = brain
        .augment_with_plan(&guest, AmalgamationSource::ExternalGenome, Some(plan))
        .await;
    let error = result.expect_err("third mapping must fail");
    assert!(format!("{error:?}").contains("plan mapping"), "{error:?}");
    assert!(
        !format!("{error:?}").contains("Rollback could not remove"),
        "{error:?}"
    );
    assert!(brain.pending_cleared());
    assert_eq!(brain.last_history_status().as_deref(), Some("cancelled"));
    let after = brain.snapshot().await;
    assert_eq!(after.areas.len() - before.areas.len(), 0, "area delta");
    assert_eq!(
        after.regions.len() - before.regions.len(),
        0,
        "region delta"
    );
    assert_eq!(
        after.morphologies.len() - before.morphologies.len(),
        0,
        "morphology delta"
    );
    assert_eq!(
        after.mappings, before.mappings,
        "mappings (host IO outgoing)"
    );
    assert_eq!(
        after.outgoing_synapses, before.outgoing_synapses,
        "outgoing synapses of every host area"
    );
    assert_eq!(after, before);
    let io = brain
        .state
        .connectome_service
        .get_cortical_area(&io_in)
        .await
        .unwrap();
    assert_eq!(io.outgoing_synapse_count, 0);
}

/// (d) A host area the wiring ends on changed size between queue and confirm: confirm is refused
/// and nothing is created or changed.
#[tokio::test]
async fn host_io_resized_between_queue_and_confirm_is_refused() {
    let brain = build_host(1_000_000).await;
    let io = add_host_io(&brain, false, 14).await;
    let (guest, port) = fit_guest();
    let id = brain
        .queue_with_plan(&guest, wiring_plan(&port, &io, 14, 14))
        .await
        .expect("queues");
    brain
        .state
        .genome_service
        .update_cortical_area(
            &io,
            HashMap::from([("cortical_dimensions".to_string(), json!([12, 1, 1]))]),
        )
        .await
        .expect("resize host io");
    assert_eq!(
        brain
            .state
            .connectome_service
            .get_cortical_area(&io)
            .await
            .unwrap()
            .dimensions,
        (12, 1, 1)
    );

    let before = brain.snapshot().await;
    let error = brain.confirm(&id).await.expect_err("must be refused");
    assert!(format!("{error:?}").contains("changed size"), "{error:?}");
    assert_eq!(brain.snapshot().await, before);
}

/// (f) The region, areas, morphology and mappings a plan created are in the saved genome and come
/// back from loading it.
#[tokio::test]
async fn plan_wiring_survives_genome_save_and_load() {
    let brain = build_host(1_000_000).await;
    let io = add_host_io(&brain, false, 14).await;
    let (guest, port) = fit_guest();
    let (_, result) = brain
        .augment_with_plan(
            &guest,
            AmalgamationSource::ExternalGenome,
            Some(wiring_plan(&port, &io, 14, 14)),
        )
        .await;
    result.expect("augment succeeds");

    let saved = brain
        .state
        .genome_service
        .save_genome(feagi_services::types::SaveGenomeParams {
            genome_id: None,
            genome_title: None,
        })
        .await
        .expect("save");
    let loaded = feagi_evolutionary::load_genome_from_json(&saved).expect("load");

    let adapter = adapter_id();
    let adapter_area = loaded.cortical_areas.get(&adapter).expect("adapter area");
    assert_eq!(adapter_area.dimensions.width, 14);
    let region = loaded
        .brain_regions
        .values()
        .find(|r| r.name == "block_adapter")
        .expect("adapter region");
    assert!(region.cortical_areas.contains(&adapter));
    let morphology = loaded.morphologies.get(STRIP).expect("morphology");
    match &morphology.parameters {
        MorphologyParameters::Patterns { patterns } => assert_eq!(patterns.len(), 14),
        other => panic!("not a patterns morphology: {other:?}"),
    }
    let dst = adapter_area
        .properties
        .get("cortical_mapping_dst")
        .and_then(Value::as_object)
        .expect("adapter mapping");
    assert!(dst.contains_key(&io), "{dst:?}");
    let port_new = loaded
        .cortical_areas
        .values()
        .find(|a| a.name == "port_area")
        .expect("port area");
    assert_eq!(port_new.dimensions.width, 14);
    let into_adapter = port_new
        .properties
        .get("cortical_mapping_dst")
        .and_then(Value::as_object)
        .expect("port mapping");
    assert!(
        into_adapter.contains_key(&adapter.as_base_64()),
        "{into_adapter:?}"
    );
}

/// P2: a plan with no guest areas applies later as its own call: the block is already on the host
/// (its areas are host areas), and the plan adds only the adapter and the wiring.
#[tokio::test]
async fn plan_without_guest_areas_wires_existing_host_areas_later() {
    let brain = build_host(1_000_000).await;
    let io = add_host_io(&brain, false, 14).await;
    // The block was added earlier, sized but unwired: a 14 wide host port.
    let port = host_area_id(b'p');
    let host_region = brain.region_by_name("host_circuit").await.region_id;
    let mut params = host_area_params(&port, "late_port", &host_region);
    params.dimensions = (14, 1, 1);
    brain
        .state
        .genome_service
        .create_cortical_areas(vec![params])
        .await
        .expect("port");
    let mut plan = wiring_plan(&port, &io, 14, 14);
    plan["areas"] = json!([]);

    let before = brain.snapshot().await;
    let (_, result) = brain
        .augment_with_plan(
            &empty_guest(),
            AmalgamationSource::ExternalGenome,
            Some(plan),
        )
        .await;
    let response = result.expect("later wiring applies");
    assert_eq!(count(&response, "imported_new_area_count"), 0);
    assert_eq!(count(&response, "plan_adapter_area_count"), 1);
    assert_eq!(count(&response, "plan_mapping_count"), 2);
    let after = brain.snapshot().await;
    assert_eq!(
        after.areas.len() - before.areas.len(),
        1,
        "only the adapter area"
    );
    assert_eq!(
        brain
            .state
            .connectome_service
            .get_cortical_area(&adapter_id().as_base_64())
            .await
            .unwrap()
            .outgoing_synapse_count,
        14
    );
}

// ---------------------------------------------------------------------------------------------
// Block wiring as its own call
// ---------------------------------------------------------------------------------------------

struct Added {
    block_region_id: String,
    port: String,
    io: String,
}

/// Add the guest block with its port widened to 14 (dimensions-only plan) and a 14 wide host IO.
async fn add_block(brain: &TestBrain) -> Added {
    let io = add_host_io(brain, false, 14).await;
    let (guest, port) = fit_guest();
    let (_, result) = brain
        .augment_with_plan(
            &guest,
            AmalgamationSource::ExternalGenome,
            Some(fit_plan_json(&port, [14, 1, 1])),
        )
        .await;
    result.expect("block added");
    Added {
        block_region_id: brain.region_by_name(GUEST_TITLE).await.region_id,
        port: brain.area_id("port_area").await,
        io,
    }
}

fn stamp() -> Value {
    json!({ "role": "body", "sizes": [14, 1] })
}

fn wiring_request(added: &Added, rows: Vec<Value>) -> Value {
    json!({
        "block_region_id": added.block_region_id,
        "adapter": {
            "region_name": "wired_adapter",
            "areas": [{
                "cortical_id": adapter_id().as_base_64(),
                "name": "adapter_a",
                "dimensions": [14, 1, 1],
            }],
        },
        "morphologies": [{ "name": STRIP, "patterns": rows }],
        "mappings": [
            { "src": added.port, "dst": adapter_id().as_base_64(), "rules": [rule()] },
            { "src": adapter_id().as_base_64(), "dst": added.io, "rules": [rule()] },
        ],
        "stamp": stamp(),
    })
}

async fn wire(brain: &TestBrain, body: Value) -> Result<HandlerResponse, ApiError> {
    post_block_wiring(
        State(brain.state.clone()),
        Json(serde_json::from_value(body).expect("request")),
    )
    .await
    .map(|json| json.0)
}

async fn unwire(brain: &TestBrain, adapter_region_id: &str) -> Result<HandlerResponse, ApiError> {
    post_block_wiring_removal(
        State(brain.state.clone()),
        Json(
            serde_json::from_value(json!({ "adapter_region_id": adapter_region_id }))
                .expect("request"),
        ),
    )
    .await
    .map(|json| json.0)
}

fn region_id_of(response: &HandlerResponse) -> String {
    response["adapter_region_id"]
        .as_str()
        .expect("id")
        .to_string()
}

fn permuted_rows() -> Vec<Value> {
    (0..14)
        .map(|i| json!([[i, 0, 0], [13 - i, 0, 0]]))
        .collect()
}

/// (a) Wiring an added block creates exactly one region (the adapter), 14 adapter -> IO
/// synapses, and the adapter region carries its marker and stamp, readable through the region API.
#[tokio::test]
async fn block_wiring_creates_only_the_adapter_region() {
    let brain = build_host(1_000_000).await;
    let added = add_block(&brain).await;
    let before = brain.snapshot().await;

    let response = wire(&brain, wiring_request(&added, strip_rows(14)))
        .await
        .expect("wired");
    let after = brain.snapshot().await;
    assert_eq!(after.regions.len() - before.regions.len(), 1, "regions");
    assert_eq!(after.areas.len() - before.areas.len(), 1, "areas");
    assert_eq!(response["mappings"][1]["synapse_count"], json!(14));
    let adapter = brain
        .state
        .connectome_service
        .get_cortical_area(&adapter_id().as_base_64())
        .await
        .unwrap();
    assert_eq!(adapter.outgoing_synapse_count, 14);

    let region = brain
        .state
        .connectome_service
        .get_brain_region(&region_id_of(&response))
        .await
        .expect("adapter region");
    assert_eq!(
        region.properties["adapter_for"],
        json!(added.block_region_id)
    );
    assert_eq!(region.properties["stamp"], stamp());
    assert_eq!(region.name, "wired_adapter");
    assert_eq!(region.cortical_areas, vec![adapter_id().as_base_64()]);
}

/// (b) Bad wiring plans are refused with a 400 and nothing changes.
#[tokio::test]
async fn invalid_block_wiring_is_refused_and_changes_nothing() {
    let brain = build_host(1_000_000).await;
    brain
        .state
        .connectome_service
        .create_morphology("host_morph".to_string(), function_morphology())
        .await
        .expect("host morphology");
    let added = add_block(&brain).await;
    let io_adapter = {
        use feagi_structures::genomic::cortical_area::IOCorticalAreaConfigurationFlag::Boolean;
        Boolean
            .as_io_cortical_id(true, *b"adp", 0u8.into(), 0u8.into())
            .as_base_64()
    };
    let ghost = cortical_id(b'c', b'z').as_base_64();
    type Edit<'a> = Box<dyn Fn(&mut Value) + 'a>;
    let cases: Vec<(&str, Edit<'_>, &str)> = vec![
        (
            "unknown end",
            Box::new(|r| r["mappings"][1]["dst"] = json!(ghost)),
            "is not a guest area, an adapter area or an existing host area",
        ),
        (
            "io adapter area",
            Box::new(|r| r["adapter"]["areas"][0]["cortical_id"] = json!(io_adapter)),
            "is an IO area",
        ),
        (
            "duplicate morphology",
            Box::new(|r| {
                let first = r["morphologies"][0].clone();
                r["morphologies"].as_array_mut().unwrap().push(first);
            }),
            "defined twice",
        ),
        (
            "morphology clash",
            Box::new(|r| r["morphologies"][0]["name"] = json!("host_morph")),
            "clashes with a guest or host morphology",
        ),
        (
            "rows outside the end",
            Box::new(|r| r["morphologies"][0]["patterns"][13] = json!([[13, 0, 0], [14, 0, 0]])),
            "is outside the destination area",
        ),
        (
            "unknown block",
            Box::new(|r| r["block_region_id"] = json!(new_region_id())),
            "does not exist",
        ),
    ];
    for (label, edit, expected) in cases {
        let mut body = wiring_request(&added, strip_rows(14));
        edit(&mut body);
        let before = brain.snapshot().await;
        let error = wire(&brain, body).await.expect_err(label);
        assert_eq!(error.code, 400, "{label}");
        assert!(
            format!("{error:?}").contains(expected),
            "{label}: expected '{expected}' in {error:?}"
        );
        assert_eq!(brain.snapshot().await, before, "{label}: host changed");
    }
}

/// (c) Rewire with a permuted row set replaces the old mappings and keeps the region count. A
/// failure in the create part keeps the old adapter and changes nothing.
#[tokio::test]
async fn rewire_replaces_the_adapter_or_keeps_the_old_one() {
    let brain = build_host(1_000_000).await;
    let added = add_block(&brain).await;
    let first = wire(&brain, wiring_request(&added, strip_rows(14)))
        .await
        .expect("wired");
    let old_id = region_id_of(&first);
    let wired = brain.snapshot().await;
    let original_rows = format!(
        "{:?}",
        brain
            .state
            .connectome_service
            .get_morphologies()
            .await
            .unwrap()[STRIP]
            .parameters
    );

    // Injected failure: the second adapter mapping carries a rule the mapping service refuses.
    let mut failing = wiring_request(&added, permuted_rows());
    failing["replaces_adapter_region_id"] = json!(old_id);
    failing["mappings"][1]["rules"] = json!([{ "morphology_id": STRIP, "plasticity_flag": true }]);
    let error = wire(&brain, failing).await.expect_err("create part fails");
    assert!(
        format!("{error:?}").contains("The previous adapter was kept"),
        "{error:?}"
    );
    assert_eq!(brain.snapshot().await, wired, "old adapter intact");
    let kept = brain
        .state
        .connectome_service
        .get_morphologies()
        .await
        .unwrap();
    assert_eq!(
        format!("{:?}", kept[STRIP].parameters),
        original_rows,
        "old morphology kept"
    );
    let old_region = brain
        .state
        .connectome_service
        .get_brain_region(&old_id)
        .await
        .expect("old region kept");
    assert_eq!(old_region.properties["stamp"], stamp());

    let mut rewire = wiring_request(&added, permuted_rows());
    rewire["replaces_adapter_region_id"] = json!(old_id);
    let response = wire(&brain, rewire).await.expect("rewired");
    let after = brain.snapshot().await;
    assert_eq!(after.regions.len(), wired.regions.len(), "region count");
    assert!(!after.regions.contains(&old_id), "old region gone");
    assert!(after.regions.contains(&region_id_of(&response)));
    assert_eq!(response["replaced_adapter_region_id"], json!(old_id));
    assert_eq!(response["mappings"][1]["synapse_count"], json!(14));
    let morphologies = brain
        .state
        .connectome_service
        .get_morphologies()
        .await
        .unwrap();
    let rows = format!("{:?}", morphologies[STRIP].parameters);
    assert_ne!(rows, original_rows, "new row set replaced the old");
}

/// (d) Removing the adapter takes the area, region, morphology and mappings back to the state
/// before the wiring.
#[tokio::test]
async fn removing_the_adapter_restores_the_pre_wiring_state() {
    let brain = build_host(1_000_000).await;
    let added = add_block(&brain).await;
    let before = brain.snapshot().await;
    let response = wire(&brain, wiring_request(&added, strip_rows(14)))
        .await
        .expect("wired");
    assert_ne!(brain.snapshot().await, before);

    let removed = unwire(&brain, &region_id_of(&response))
        .await
        .expect("removed");
    assert_eq!(removed["removed_area_count"], json!(1));
    assert_eq!(brain.snapshot().await, before);

    let error = unwire(&brain, &added.block_region_id)
        .await
        .expect_err("a block region is not an adapter");
    assert_eq!(error.code, 400);
    assert_eq!(brain.snapshot().await, before);
}

/// (e) The adapter marker, the caller's stamp and the block's published-to-live id map are in the
/// saved genome and identical after loading it.
#[tokio::test]
async fn adapter_marker_stamp_and_block_remap_survive_save_and_load() {
    let brain = build_host(1_000_000).await;
    let added = add_block(&brain).await;
    let response = wire(&brain, wiring_request(&added, strip_rows(14)))
        .await
        .expect("wired");
    let adapter_region_id = region_id_of(&response);
    let live_block = brain
        .state
        .connectome_service
        .get_brain_region(&added.block_region_id)
        .await
        .unwrap();
    let published_to_live = live_block.properties["published_to_live"].clone();
    assert_eq!(
        published_to_live.as_object().map(|m| m.len()),
        Some(2),
        "both custom guest areas remapped: {published_to_live}"
    );
    assert_eq!(
        live_block.properties["source_release_id"],
        json!("release-1")
    );
    assert_eq!(live_block.properties["source_catalog"], json!("staging"));

    let saved = brain
        .state
        .genome_service
        .save_genome(feagi_services::types::SaveGenomeParams {
            genome_id: None,
            genome_title: None,
        })
        .await
        .expect("save");
    let loaded = feagi_evolutionary::load_genome_from_json(&saved).expect("load");
    let adapter = &loaded.brain_regions[&adapter_region_id];
    assert_eq!(
        adapter.properties["adapter_for"],
        json!(added.block_region_id)
    );
    assert_eq!(adapter.properties["stamp"], stamp());
    let block = &loaded.brain_regions[&added.block_region_id];
    assert_eq!(block.properties["published_to_live"], published_to_live);
    assert_eq!(block.properties["source_release_id"], json!("release-1"));
    assert_eq!(block.properties["source_catalog"], json!("staging"));
}

// ---------------------------------------------------------------------------------------------
// Replacing an adapter leaves everything outside it unchanged
// ---------------------------------------------------------------------------------------------

/// A second adapter area, so a replacement can change the adapter's shape.
fn second_adapter_id() -> CorticalID {
    cortical_id(b'c', b'y')
}

/// Adapter variant one: a single adapter area between the block port and the host IO.
fn adapter_request_one(added: &Added) -> Value {
    wiring_request(added, strip_rows(14))
}

/// Adapter variant two: renamed region, renamed first area, a second area chained after it, a
/// different stamp and a permuted row set. Every mapping still carries 14 synapses.
fn adapter_request_two(added: &Added) -> Value {
    let first = adapter_id().as_base_64();
    let second = second_adapter_id().as_base_64();
    json!({
        "block_region_id": added.block_region_id,
        "adapter": {
            "region_name": "rewired_adapter",
            "areas": [
                { "cortical_id": first, "name": "adapter_a_renamed", "dimensions": [14, 1, 1] },
                { "cortical_id": second, "name": "adapter_b", "dimensions": [14, 1, 1] },
            ],
        },
        "morphologies": [{ "name": STRIP, "patterns": permuted_rows() }],
        "mappings": [
            { "src": added.port, "dst": first, "rules": [rule()] },
            { "src": first, "dst": second, "rules": [rule()] },
            { "src": second, "dst": added.io, "rules": [rule()] },
        ],
        "stamp": { "role": "body", "sizes": [14, 1], "revision": 2 },
    })
}

/// Same request as `request`, asking to replace the adapter region `old_id`.
fn replacing(mut request: Value, old_id: &str) -> Value {
    request["replaces_adapter_region_id"] = json!(old_id);
    request
}

/// An area's `cortical_mapping_dst` as text, with the adapter's own destination keys removed so
/// states with and without an adapter compare on what the host and the block hold themselves.
fn mapping_without_adapter(text: &str, adapter_ids: &[String]) -> String {
    let mut value: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    if let Some(map) = value.as_object_mut() {
        for id in adapter_ids {
            map.remove(id);
        }
        if map.is_empty() {
            return "null".to_string();
        }
    }
    value.to_string()
}

/// Mappings (adapter keys removed) and outgoing synapse counts of the given areas.
fn area_view(
    snapshot: &HostSnapshot,
    ids: &[String],
    adapter_ids: &[String],
) -> std::collections::BTreeMap<String, (String, usize)> {
    ids.iter()
        .map(|id| {
            (
                id.clone(),
                (
                    mapping_without_adapter(&snapshot.mappings[id], adapter_ids),
                    snapshot.outgoing_synapses[id],
                ),
            )
        })
        .collect()
}

/// What an adapter region holds, read back through the services: member areas with their name,
/// width and outgoing synapses, the region name and stamp, and the morphology rows.
async fn adapter_view(brain: &TestBrain, region_id: &str) -> Value {
    let connectome = &brain.state.connectome_service;
    let region = connectome
        .get_brain_region(region_id)
        .await
        .expect("adapter region");
    let mut members = region.cortical_areas.clone();
    members.sort();
    let mut areas = serde_json::Map::new();
    for id in &members {
        let info = connectome.get_cortical_area(id).await.expect("area");
        areas.insert(
            id.clone(),
            json!([info.name, info.dimensions.0, info.outgoing_synapse_count]),
        );
    }
    let morphologies = connectome.get_morphologies().await.expect("morphologies");
    json!({
        "name": region.name,
        "stamp": region.properties["stamp"],
        "adapter_for": region.properties["adapter_for"],
        "areas": areas,
        "rows": format!("{:?}", morphologies[STRIP].parameters),
    })
}

/// A replace deletes and recreates the adapter's areas under a new region id, and must leave the
/// block's internal areas and mappings, the unrelated region and every other area, region,
/// morphology and synapse count unchanged. Posting the same adapter again as a replace is
/// idempotent, and a changed adapter is reflected in the adapter region only.
#[tokio::test]
async fn replacing_an_adapter_leaves_everything_outside_it_unchanged() {
    let brain = build_host(1_000_000).await;
    let added = add_block(&brain).await;
    let connectome = &brain.state.connectome_service;
    let block = brain.region_by_name(GUEST_TITLE).await;
    assert_eq!(block.cortical_areas.len(), 2, "block has two areas");
    let other = block
        .cortical_areas
        .iter()
        .find(|id| **id != added.port)
        .expect("second block area")
        .clone();

    // The block's internal mapping gets a pattern morphology so it holds real synapses (3).
    connectome
        .create_morphology(
            "block_internal_strip".to_string(),
            PlanMorphology {
                name: "block_internal_strip".to_string(),
                patterns: (0..3).map(|i| [[i, 0, 0], [i, 0, 0]]).collect(),
            }
            .to_morphology(),
        )
        .await
        .expect("block morphology");
    let internal = connectome
        .update_cortical_mapping(
            added.port.clone(),
            other.clone(),
            vec![json!({ "morphology_id": "block_internal_strip" })],
        )
        .await
        .expect("block internal mapping");
    assert_eq!(internal, 3, "block internal synapses");

    // The unrelated region (two areas, one mapping with one synapse).
    connectome
        .create_morphology(
            "unrelated_strip".to_string(),
            PlanMorphology {
                name: "unrelated_strip".to_string(),
                patterns: vec![[[0, 0, 0], [0, 0, 0]]],
            }
            .to_morphology(),
        )
        .await
        .expect("unrelated morphology");
    let unrelated = connectome
        .update_cortical_mapping(
            brain.host_area_ids[0].clone(),
            brain.host_area_ids[1].clone(),
            vec![json!({ "morphology_id": "unrelated_strip" })],
        )
        .await
        .expect("unrelated mapping");
    assert_eq!(unrelated, 1, "unrelated synapses");
    let unrelated_region = brain.region_by_name("host_circuit").await;

    let adapter_ids = vec![adapter_id().as_base_64(), second_adapter_id().as_base_64()];
    let untouched: Vec<String> = brain
        .host_area_ids
        .iter()
        .cloned()
        .chain([added.io.clone(), other.clone()])
        .collect();
    let block_and_port: Vec<String> = untouched
        .iter()
        .cloned()
        .chain([added.port.clone()])
        .collect();
    let before = brain.snapshot().await;
    assert_eq!(before.outgoing_synapses[&added.port], 3);

    // Adapter one, then the same adapter again as a replace: a new region id, the same result.
    let first = wire(&brain, adapter_request_one(&added))
        .await
        .expect("adapter posted");
    let first_id = region_id_of(&first);
    let one = brain.snapshot().await;
    let one_view = adapter_view(&brain, &first_id).await;
    assert_eq!(
        one.outgoing_synapses[&added.port], 17,
        "3 internal + 14 adapter"
    );

    let again = wire(&brain, replacing(adapter_request_one(&added), &first_id))
        .await
        .expect("identical adapter replaces");
    let again_id = region_id_of(&again);
    assert_ne!(again_id, first_id, "a replace creates a new region id");
    assert_eq!(again["replaced_adapter_region_id"], json!(first_id));
    assert!(connectome.get_brain_region(&first_id).await.is_err());
    let two = brain.snapshot().await;
    assert_eq!(
        adapter_view(&brain, &again_id).await,
        one_view,
        "idempotent adapter"
    );
    assert_eq!(
        area_view(&two, &block_and_port, &[]),
        area_view(&one, &block_and_port, &[]),
        "idempotent replace changed block or host areas"
    );
    assert_eq!(two.areas, one.areas);
    assert_eq!(two.morphologies, one.morphologies);
    assert_eq!(two.modulators, one.modulators);
    assert_eq!(two.classifiers, one.classifiers);
    assert_eq!(
        two.mappings, one.mappings,
        "idempotent replace changed a mapping"
    );
    assert_eq!(two.outgoing_synapses, one.outgoing_synapses);
    assert_eq!(two.region_members.len(), one.region_members.len());

    // A changed adapter replaces the adapter and nothing else.
    let changed = wire(&brain, replacing(adapter_request_two(&added), &again_id))
        .await
        .expect("changed adapter replaces");
    let changed_id = region_id_of(&changed);
    assert_eq!(changed["replaced_adapter_region_id"], json!(again_id));
    assert!(connectome.get_brain_region(&again_id).await.is_err());
    let three = brain.snapshot().await;
    let changed_view = adapter_view(&brain, &changed_id).await;
    assert_eq!(changed_view["name"], json!("rewired_adapter"));
    assert_eq!(changed_view["stamp"]["revision"], json!(2));
    assert_eq!(changed_view["adapter_for"], json!(added.block_region_id));
    let areas = changed_view["areas"].as_object().expect("areas");
    assert_eq!(areas.len(), 2, "both adapter areas present");
    assert_eq!(
        areas[&adapter_ids[0]],
        json!(["adapter_a_renamed", 14, 14]),
        "first adapter area renamed, chained to the second"
    );
    assert_eq!(areas[&adapter_ids[1]], json!(["adapter_b", 14, 14]));
    assert_ne!(changed_view["rows"], one_view["rows"], "rows replaced");

    // Outside the adapter: block, port and unrelated areas hold the same mappings and synapses
    // after the changed replace as after the first post, and the unrelated region and block
    // internals also equal the state before any adapter.
    assert_eq!(
        area_view(&three, &block_and_port, &[]),
        area_view(&one, &block_and_port, &[]),
        "changed replace altered block, port or host areas"
    );
    assert_eq!(
        area_view(&three, &untouched, &adapter_ids),
        area_view(&before, &untouched, &adapter_ids),
        "block internals or unrelated areas differ from before the adapter"
    );
    assert_eq!(
        mapping_without_adapter(&three.mappings[&added.port], &adapter_ids),
        mapping_without_adapter(&before.mappings[&added.port], &adapter_ids),
        "block internal mapping on the port"
    );
    assert_eq!(three.outgoing_synapses[&other], 0);
    assert_eq!(three.outgoing_synapses[&added.port], 17);
    assert_eq!(
        three.outgoing_synapses[&brain.host_area_ids[0]], 1,
        "unrelated synapses"
    );
    for region in [
        &unrelated_region.region_id,
        &added.block_region_id,
        &brain.root_id,
    ] {
        let members = |s: &HostSnapshot| s.region_members.get(region).cloned();
        let strip = |members: Option<Vec<String>>| {
            members.map(|m| {
                m.into_iter()
                    .filter(|id| !adapter_ids.contains(id))
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(
            strip(members(&three)),
            strip(members(&before)),
            "members of {region}"
        );
    }
    assert_eq!(
        three.morphologies.len(),
        before.morphologies.len() + 1,
        "only the strip is new"
    );
    assert!(three.morphologies.contains(STRIP));
    assert_eq!(three.modulators, before.modulators);
    assert_eq!(three.classifiers, before.classifiers);
    let regions_now: BTreeSet<String> = three
        .regions
        .iter()
        .filter(|id| **id != changed_id)
        .cloned()
        .collect();
    assert_eq!(
        regions_now, before.regions,
        "only the adapter region is new"
    );
    let areas_now: BTreeSet<String> = three
        .areas
        .iter()
        .filter(|id| !adapter_ids.contains(id))
        .cloned()
        .collect();
    assert_eq!(areas_now, before.areas, "only the adapter areas are new");
}

/// Amalgamation never imports IO ownership: the guest's plates are discarded, its new IO areas
/// arrive Unassigned, and a guest area id that collides with a host area leaves the host's plate
/// membership intact.
#[tokio::test]
async fn guest_io_plates_are_discarded_and_host_plate_wins() {
    use feagi_structures::genomic::cortical_area::IOCorticalAreaConfigurationFlag::Boolean;
    use feagi_structures::genomic::io_plates::IoPlate;

    let brain = build_host(1_000_000).await;
    let host_io = add_host_io(&brain, true, 2).await;
    let owner = uuid::Uuid::now_v7().to_string();
    let host_plate = brain
        .state
        .connectome_service
        .assign_io_areas(&owner, "host agent", vec![host_io.clone()])
        .await
        .expect("host plate");

    let colliding = Boolean.as_io_cortical_id(true, *b"tst", 0u8.into(), 0u8.into());
    let fresh = Boolean.as_io_cortical_id(false, *b"tst", 1u8.into(), 0u8.into());
    let mut guest = empty_guest();
    for (id, name, x, kind) in [
        (
            colliding,
            "guest_io_same",
            0,
            CorticalAreaType::BrainInput(Boolean),
        ),
        (
            fresh,
            "guest_io_new",
            5,
            CorticalAreaType::BrainOutput(Boolean),
        ),
    ] {
        let mut area = guest_area(id, name, kind, x);
        area.properties
            .insert("io_plate_id".to_string(), json!("guest-plate"));
        add_area(&mut guest, area);
    }
    guest.io_plates.insert(
        "guest-plate".to_string(),
        IoPlate {
            owner_agent_uuid: uuid::Uuid::now_v7().to_string(),
            label: "guest agent".to_string(),
            anchor: [0, 0, 0],
            reservation_scope: Some("guest".to_string()),
            index_map: Default::default(),
        },
    );

    let (_, result) = brain
        .augment(&guest, AmalgamationSource::ExternalGenome)
        .await;
    result.expect("augment succeeds");

    let service = &brain.state.connectome_service;
    let plates = service.list_io_plates().await.unwrap();
    assert_eq!(plates.len(), 1, "only the host plate remains");
    assert_eq!(plates[0].plate_id, host_plate);
    assert_eq!(plates[0].owner_agent_uuid, owner);
    assert_eq!(plates[0].area_ids, vec![host_io.clone()]);
    let new_id = fresh.as_base_64();
    assert!(service.cortical_area_exists(&new_id).await.unwrap());
    assert!(service
        .get_io_plate_for_area(&new_id)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        service
            .get_io_plate_for_area(&host_io)
            .await
            .unwrap()
            .unwrap()
            .plate_id,
        host_plate
    );
}

/// A guest IO area that carried a plate arrives unwired (mappings into and out of it are not
/// imported); a guest IO area that never had one keeps its wiring.
#[tokio::test]
async fn guest_plated_io_areas_arrive_unwired_never_owned_keep_wiring() {
    use feagi_structures::genomic::cortical_area::IOCorticalAreaConfigurationFlag::Boolean;
    use feagi_structures::genomic::io_plates::IoPlate;

    let brain = build_host(1_000_000).await;
    let plated = Boolean.as_io_cortical_id(true, *b"tst", 4u8.into(), 0u8.into());
    let free = Boolean.as_io_cortical_id(true, *b"tst", 5u8.into(), 0u8.into());
    let inner = cortical_id(b'c', 9);
    let mut guest = empty_guest();
    for (id, name, x, kind) in [
        (
            plated,
            "guest_plated",
            0,
            CorticalAreaType::BrainInput(Boolean),
        ),
        (free, "guest_free", 5, CorticalAreaType::BrainInput(Boolean)),
        (inner, "guest_inner", 10, custom_kind()),
    ] {
        add_area(&mut guest, guest_area(id, name, kind, x));
    }
    guest
        .cortical_areas
        .get_mut(&plated)
        .unwrap()
        .properties
        .insert("io_plate_id".to_string(), json!("guest-plate"));
    guest.io_plates.insert(
        "guest-plate".to_string(),
        IoPlate {
            owner_agent_uuid: uuid::Uuid::now_v7().to_string(),
            label: "guest agent".to_string(),
            anchor: [0, 0, 0],
            reservation_scope: None,
            index_map: Default::default(),
        },
    );
    add_mapping(&mut guest, &plated, &inner, "projector", &[]);
    add_mapping(&mut guest, &inner, &plated, "projector", &[]);
    add_mapping(&mut guest, &free, &inner, "projector", &[]);

    let (_, result) = brain
        .augment(&guest, AmalgamationSource::ExternalGenome)
        .await;
    result.expect("augment succeeds");

    let service = &brain.state.connectome_service;
    let inner_id = brain.area_id("guest_inner").await;
    let mapped = |id: String| {
        let service = service.clone();
        async move {
            let area = service.get_cortical_area(&id).await.unwrap();
            area.properties
                .get("cortical_mapping_dst")
                .and_then(|v| v.as_object())
                .map(|o| o.len())
                .unwrap_or(0)
        }
    };
    assert_eq!(
        mapped(plated.as_base_64()).await,
        0,
        "plated guest area: nothing out"
    );
    assert_eq!(
        mapped(inner_id).await,
        0,
        "nothing back into the plated guest area"
    );
    assert_eq!(
        mapped(free.as_base_64()).await,
        1,
        "never-plated guest area keeps its wiring"
    );
    assert!(service
        .get_io_plate_for_area(&plated.as_base_64())
        .await
        .unwrap()
        .is_none());
}
